//! Presented planes as one image: the console's display puts later planes
//! (the interface) over plane 0 (the scene). Series S titles use this for a
//! smaller scene plane under a larger interface plane.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::Host;

/// The most planes the compositor takes. Retail use observed so far is two;
/// the cap keeps a bad count from sizing host objects without bound.
pub(crate) const MAX_PLANES: usize = 8;

/// Whether planes after the first are composed over it (`VICTORY_PLANES`;
/// on by default, `0` turns composition off and preserves the old
/// first-plane-only present). It acts only when the title presents more
/// than one plane, so the default costs nothing for Series X presents.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PLANES").is_none_or(|v| v != "0"))
}

/// A plane ready for the compositor: its texture and a shader-view format
/// legal for that texture.
#[derive(Clone, Copy)]
pub(crate) struct PlaneInput<'a> {
    pub(crate) texture: &'a ID3D12Resource,
    pub(crate) view_format: DXGI_FORMAT,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// One command-list slot's descriptors. A slot is not reused until the
/// submission recorded with it has finished, so overwriting its descriptors
/// cannot disturb work in flight.
struct Descriptors {
    srvs: ID3D12DescriptorHeap,
    srv_count: u32,
    rtvs: ID3D12DescriptorHeap,
}

/// The fullscreen-triangle compositor. Plane 0 is written opaque; later
/// planes are blended as premultiplied alpha (`ONE`, `INV_SRC_ALPHA`), the
/// ordering and alpha model verified by the upstream Series S menu renders.
pub(crate) struct Compositor {
    pub(crate) format: DXGI_FORMAT,
    root: ID3D12RootSignature,
    opaque: ID3D12PipelineState,
    overlay: ID3D12PipelineState,
    slots: Vec<Descriptors>,
    srv_stride: u32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Compositor {}
// SAFETY: as above.
unsafe impl Sync for Compositor {}

const SHADER: &str = r#"
Texture2D<float4> tex : register(t0);
SamplerState smp : register(s0);
void vs(uint id : SV_VertexID, out float4 pos : SV_Position, out float2 uv : TEXCOORD) {
    uv = float2((id << 1) & 2, id & 2);
    pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}
float4 ps(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target {
    return tex.Sample(smp, uv);
}
"#;

/// The compositor's root signature, serialized explicitly rather than read
/// from the shader blob (vkd3d-shader's D3DCompile does not embed one).
fn root_signature(device: &ID3D12Device) -> windows::core::Result<ID3D12RootSignature> {
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        NumDescriptors: 1,
        OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        ..Default::default()
    };
    let parameter = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: 1,
                pDescriptorRanges: &range,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
    };
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
        ..Default::default()
    };
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 1,
        pParameters: &parameter,
        NumStaticSamplers: 1,
        pStaticSamplers: &sampler,
        ..Default::default()
    };
    let mut blob = None;
    let mut error = None;
    // SAFETY: `desc` points at the live range, parameter and sampler for
    // the call; the returned blob is read in full before it is released.
    unsafe {
        if let Err(e) = D3D12SerializeRootSignature(
            &desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut error),
        ) {
            if let Some(error) = error {
                let text = std::slice::from_raw_parts(
                    error.GetBufferPointer().cast::<u8>(),
                    error.GetBufferSize(),
                );
                tracing::warn!("present compositor root signature: {}", String::from_utf8_lossy(text));
            }
            return Err(e);
        }
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.CreateRootSignature(0, bytes)
    }
}

impl Compositor {
    pub(crate) fn new(device: &ID3D12Device, format: DXGI_FORMAT) -> windows::core::Result<Self> {
        use windows::core::s;
        let vs = crate::host::compile(SHADER, s!("vs"), s!("vs_5_1"))?;
        let ps = crate::host::compile(SHADER, s!("ps"), s!("ps_5_1"))?;
        let root = root_signature(device)?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        let make = |blend: bool| {
            let mut rt = D3D12_RENDER_TARGET_BLEND_DESC {
                RenderTargetWriteMask: 15,
                ..Default::default()
            };
            if blend {
                rt.BlendEnable = true.into();
                rt.SrcBlend = D3D12_BLEND_ONE;
                rt.DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
                rt.BlendOp = D3D12_BLEND_OP_ADD;
                rt.SrcBlendAlpha = D3D12_BLEND_ONE;
                rt.DestBlendAlpha = D3D12_BLEND_INV_SRC_ALPHA;
                rt.BlendOpAlpha = D3D12_BLEND_OP_ADD;
            }
            let mut blends = D3D12_BLEND_DESC::default();
            blends.RenderTarget[0] = rt;
            let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
            formats[0] = format;
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: unsafe { std::mem::transmute_copy(&root) },
                VS: code(&vs),
                PS: code(&ps),
                BlendState: blends,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: false.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            // SAFETY: the description points at the live blobs and root
            // signature for the call.
            unsafe { device.CreateGraphicsPipelineState(&desc) }
        };
        let opaque = make(false)?;
        let overlay = make(true)?;
        Ok(Self {
            format,
            root,
            opaque,
            overlay,
            slots: Vec::new(),
            srv_stride: unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) },
        })
    }

    /// Records the planes over one another into `back`, already in the
    /// render-target state, with each source already readable by pixel
    /// shaders. Every plane keeps its aspect ratio inside the output. The
    /// common Series S case (1920x1080 under 3840x2160) fills it exactly;
    /// only a plane of a different shape is letterboxed instead of stretched
    /// out of shape.
    pub(crate) fn record(
        &mut self,
        host: &Host,
        slot: usize,
        list: &ID3D12GraphicsCommandList,
        planes: &[PlaneInput<'_>],
        back: &ID3D12Resource,
        output: (u32, u32),
    ) -> windows::core::Result<()> {
        let count = planes.len().min(MAX_PLANES);
        if count == 0 {
            return Ok(());
        }
        while self.slots.len() <= slot {
            // SAFETY: plain descriptor heap creation.
            unsafe {
                let srvs = host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: MAX_PLANES as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
                let rtvs = host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    NodeMask: 0,
                })?;
                self.slots.push(Descriptors {
                    srvs,
                    srv_count: MAX_PLANES as u32,
                    rtvs,
                });
            }
        }
        let descriptors = &self.slots[slot];
        if (descriptors.srv_count as usize) < count {
            return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_UNEXPECTED));
        }
        // SAFETY: an open list, live textures, our descriptor slots and
        // pipeline objects. The descriptor slot is not reused before this
        // list's submission has finished.
        unsafe {
            let cpu = descriptors.srvs.GetCPUDescriptorHandleForHeapStart();
            let gpu = descriptors.srvs.GetGPUDescriptorHandleForHeapStart();
            for (i, plane) in planes[..count].iter().enumerate() {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu.ptr + i * self.srv_stride as usize,
                };
                let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: plane.view_format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                            PlaneSlice: 0,
                            ResourceMinLODClamp: 0.0,
                        },
                    },
                };
                host.device.CreateShaderResourceView(plane.texture, Some(&view), at);
            }
            let rtv = descriptors.rtvs.GetCPUDescriptorHandleForHeapStart();
            let target = D3D12_RENDER_TARGET_VIEW_DESC {
                Format: self.format,
                ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_RENDER_TARGET_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_RTV { MipSlice: 0, PlaneSlice: 0 },
                },
            };
            host.device.CreateRenderTargetView(back, Some(&target), rtv);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            // Plane 0 is opaque, but a narrower plane's letterbox must not
            // show the previous contents of a flip-discard back buffer.
            list.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 1.0], None);
            list.SetDescriptorHeaps(&[Some(descriptors.srvs.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: output.0 as i32,
                bottom: output.1 as i32,
            }]);
            for (i, plane) in planes[..count].iter().enumerate() {
                let [x, y, w, h] = aspect_fit((plane.width, plane.height), output);
                list.RSSetViewports(&[D3D12_VIEWPORT {
                    TopLeftX: x,
                    TopLeftY: y,
                    Width: w,
                    Height: h,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]);
                list.SetPipelineState(if i == 0 { &self.opaque } else { &self.overlay });
                list.SetGraphicsRootDescriptorTable(
                    0,
                    D3D12_GPU_DESCRIPTOR_HANDLE {
                        ptr: gpu.ptr + (i as u64) * u64::from(self.srv_stride),
                    },
                );
                list.DrawInstanced(3, 1, 0, 0);
            }
        }
        Ok(())
    }
}

/// Select a legal float-sampled view of a display plane, preserving a typed
/// resource's own format. Typeless resources use the corresponding colour
/// type. Integer textures are not float-shader inputs; SNORM and UNORM are.
pub(crate) fn view_format(d: &D3D12_RESOURCE_DESC) -> Option<DXGI_FORMAT> {
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || d.DepthOrArraySize != 1
        || d.SampleDesc.Count != 1
        || d.Flags.0 & D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 != 0
    {
        return None;
    }
    match d.Format.0 {
        9 => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        23 => Some(DXGI_FORMAT_R10G10B10A2_UNORM),
        27 => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        90 => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        10 | 11 | 13 | 24 | 26 | 28 | 29 | 31 | 67 | 87 | 91 => Some(d.Format),
        _ => None,
    }
}

/// The largest rectangle of `source`'s shape inside `output`, centered:
/// `[left, top, width, height]`. Cross-multiplied integers decide the
/// limiting side, so equal aspect ratios fill the output exactly.
fn aspect_fit(source: (u32, u32), output: (u32, u32)) -> [f32; 4] {
    let (sw, sh, ow, oh) = (
        u128::from(source.0.max(1)),
        u128::from(source.1.max(1)),
        u128::from(output.0.max(1)),
        u128::from(output.1.max(1)),
    );
    if ow * sh == oh * sw {
        return [0.0, 0.0, output.0 as f32, output.1 as f32];
    }
    let scale = (ow as f64 / sw as f64).min(oh as f64 / sh as f64);
    let width = ((sw as f64 * scale).max(1.0)) as f32;
    let height = ((sh as f64 * scale).max(1.0)) as f32;
    let (out_w, out_h) = (output.0 as f32, output.1 as f32);
    [((out_w - width) / 2.0).max(0.0), ((out_h - height) / 2.0).max(0.0), width, height]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Barred;

    fn desc(format: DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 4,
            Height: 4,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        }
    }

    #[test]
    fn plane_view_formats_preserve_typed_formats_and_type_typeless() {
        assert_eq!(view_format(&desc(DXGI_FORMAT_R8G8B8A8_UNORM)), Some(DXGI_FORMAT_R8G8B8A8_UNORM));
        assert_eq!(view_format(&desc(DXGI_FORMAT_R16G16B16A16_SNORM)), Some(DXGI_FORMAT_R16G16B16A16_SNORM));
        assert_eq!(view_format(&desc(DXGI_FORMAT_R8G8B8A8_TYPELESS)), Some(DXGI_FORMAT_R8G8B8A8_UNORM));
        assert_eq!(view_format(&desc(DXGI_FORMAT_R16G16B16A16_TYPELESS)), Some(DXGI_FORMAT_R16G16B16A16_FLOAT));
        assert_eq!(view_format(&desc(DXGI_FORMAT_B8G8R8A8_TYPELESS)), Some(DXGI_FORMAT_B8G8R8A8_UNORM));
        assert_eq!(view_format(&desc(DXGI_FORMAT_R8G8B8A8_UINT)), None);
    }

    #[test]
    fn aspect_fit_fills_equal_shapes_and_letterboxes_others() {
        assert_eq!(aspect_fit((1920, 1080), (3840, 2160)), [0.0, 0.0, 3840.0, 2160.0]);
        assert_eq!(aspect_fit((16, 9), (16, 16)), [0.0, 3.5, 16.0, 9.0]);
        assert_eq!(aspect_fit((9, 16), (16, 16)), [3.5, 0.0, 9.0, 16.0]);
    }

    #[test]
    fn compositor_builds_both_pipeline_states() {
        let Some(host) = crate::host::host() else {
            eprintln!("skipping compositor initialization: no D3D12 device");
            return;
        };
        Compositor::new(&host.device, DXGI_FORMAT_R8G8B8A8_UNORM)
            .expect("create compositor root signature and both pipeline states");
    }

    /// A premultiplied half-blue plane over opaque red leaves half red and
    /// half blue. Straight-alpha blending would leave only a quarter blue.
    #[test]
    fn overlays_blend_as_premultiplied_alpha_in_order() {
        let Some(host) = crate::host::host() else {
            eprintln!("skipping compositor pixel test: no D3D12 device");
            return;
        };
        const W: u32 = 8;
        const H: u32 = 8;
        let make_texture = |state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: W as u64,
                Height: H,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: plain creation of a small device texture.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        state,
                        None,
                        &mut texture,
                    )
                    .and_then(|()| texture.ok_or_else(windows::core::Error::empty))
            }
        };
        let scene = make_texture(D3D12_RESOURCE_STATE_COMMON).expect("scene texture");
        let overlay = make_texture(D3D12_RESOURCE_STATE_COMMON).expect("overlay texture");
        let output = make_texture(D3D12_RESOURCE_STATE_COMMON).expect("output texture");
        let readback = {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 256 * u64::from(H),
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut buffer: Option<ID3D12Resource> = None;
            // SAFETY: plain creation of a small readback buffer.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut buffer,
                    )
                    .and_then(|()| buffer.ok_or_else(windows::core::Error::empty))
                    .expect("readback buffer")
            }
        };
        let list = host.new_list().expect("compositor test list");
        let commands = &list.list;
        let scene_rtv = host.rtv(Some(&scene), None);
        let overlay_rtv = host.rtv(Some(&overlay), None);
        // SAFETY: an open list and live textures created above.
        unsafe {
            use crate::host::transition as barrier;
            commands.Barred(&[
                barrier(&scene, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET),
                barrier(&overlay, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET),
                barrier(&output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET),
            ]);
            commands.ClearRenderTargetView(scene_rtv, &[1.0, 0.0, 0.0, 1.0], None);
            commands.ClearRenderTargetView(overlay_rtv, &[0.0, 0.0, 0.5, 0.5], None);
            commands.Barred(&[
                barrier(&scene, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
                barrier(&overlay, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
            ]);
        }
        let inputs = [
            PlaneInput { texture: &scene, view_format: DXGI_FORMAT_R8G8B8A8_UNORM, width: W, height: H },
            PlaneInput { texture: &overlay, view_format: DXGI_FORMAT_R8G8B8A8_UNORM, width: W, height: H },
        ];
        let mut compositor = Compositor::new(&host.device, DXGI_FORMAT_R8G8B8A8_UNORM).expect("compositor");
        compositor
            .record(host, 0, commands, &inputs, &output, (W, H))
            .expect("record two planes");
        // SAFETY: an open list and live output/readback resources.
        unsafe {
            use crate::host::transition as barrier;
            commands.Barred(&[barrier(
                &output,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&readback),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                            Width: W,
                            Height: H,
                            Depth: 1,
                            RowPitch: 256,
                        },
                    },
                },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&output),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            commands.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        }
        list.close();
        host.execute(&[&list]);
        let mut data = std::ptr::null_mut();
        // SAFETY: `execute` waited for the copy; the buffer is readback memory.
        unsafe {
            readback.Map(0, None, Some(&mut data)).expect("map readback");
            let pixel: [u8; 4] = std::slice::from_raw_parts(data.cast::<u8>(), 4).try_into().unwrap();
            readback.Unmap(0, None);
            assert!(
                pixel[0].abs_diff(127) <= 1 && pixel[1] == 0 && pixel[2].abs_diff(128) <= 1 && pixel[3] == 255,
                "premultiplied half-blue over red should be [~127, 0, ~128, 255], got {pixel:?}"
            );
        }
    }
}

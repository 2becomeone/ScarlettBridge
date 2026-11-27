//! Opt-in GPU-side buffer and constant-buffer copies (`VICTORY_GPU_CBV_COPY=1`
//! and `VICTORY_GPU_COPY_BUFFER=1` enable them; off by default).
//!
//! Reading unaligned constant buffers or title buffer copies on the CPU at
//! submission time forces a wait for every flight in the air whose shaders may
//! write that memory (`WHY_READ`). Copying directly from card-backed shadow
//! buffers on the GPU avoids the settle when enabled explicitly.

use std::sync::OnceLock;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{Interface as _, s};

use crate::host::{Barred as _, HostList, host};

/// Copy unaligned constant buffers on the GPU (`VICTORY_GPU_CBV_COPY=1`
/// enables; off by default, using CPU scratch fills).
pub(crate) fn cbv_copy_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_GPU_CBV_COPY").is_some_and(|v| v == "1"))
}

/// Copy buffer-to-buffer regions on the GPU when both endpoints have carded
/// shadow copies (`VICTORY_GPU_COPY_BUFFER=1` enables; off by default, using
/// CPU deferred copies).
pub(crate) fn buffer_copy_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_GPU_COPY_BUFFER").is_some_and(|v| v == "1"))
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=3, b0), UAV(u0), UAV(u1)"
cbuffer Params : register(b0) {
    uint src_off;
    uint dst_off;
    uint dwords;
};
RWByteAddressBuffer src : register(u0);
RWByteAddressBuffer dst : register(u1);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x < dwords) {
        dst.Store(dst_off + id.x * 4u, src.Load(src_off + id.x * 4u));
    }
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 root signatures and pipeline states are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device) -> windows::core::Result<Pass> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: static shader source and entrypoint strings; out blobs ours.
    let compiled = unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            s!("gpu_copy"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: the blob owns its error buffer bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!("gpu copy: {}", String::from_utf8_lossy(text));
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: the blob owns its bytecode; root signature is embedded.
    unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
        let pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })?;
        Ok(Pass { root, pso })
    }
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let device = &host()?.device;
        make(device)
            .inspect_err(|error| tracing::warn!(%error, "gpu copy shader unavailable"))
            .ok()
    })
    .as_ref()
}

/// Dispatches 4-byte aligned copies from `src` to `dst` in chunks fitting
/// D3D12's 65,535 thread-group limit. Callers must restore the list's compute
/// pipeline and compute root signature afterwards.
fn record_copy(
    pass: &Pass,
    list: &ID3D12GraphicsCommandList,
    src_gpu: u64,
    src_off: u64,
    dst_gpu: u64,
    dst_off: u64,
    len: u64,
) {
    const MAX_GROUPS: u64 = 65_532;
    const MAX_CHUNK: u64 = MAX_GROUPS * 64 * 4;
    let mut done = 0u64;
    // SAFETY: an open command list and live UAV-capable buffers covering the range.
    unsafe {
        list.SetComputeRootSignature(&pass.root);
        list.SetPipelineState(&pass.pso);
        while done < len {
            let chunk = (len - done).min(MAX_CHUNK);
            let cur_src = src_off + done;
            let cur_dst = dst_off + done;
            let src_base = cur_src & !255;
            let dst_base = cur_dst & !255;
            let src_rem = (cur_src & 255) as u32;
            let dst_rem = (cur_dst & 255) as u32;
            let dwords = (chunk / 4) as u32;
            let constants = [src_rem, dst_rem, dwords];
            list.SetComputeRoot32BitConstants(0, 3, constants.as_ptr().cast(), 0);
            list.SetComputeRootUnorderedAccessView(1, src_gpu + src_base);
            list.SetComputeRootUnorderedAccessView(2, dst_gpu + dst_base);
            list.Dispatch(dwords.div_ceil(64), 1, 1);
            done += chunk;
        }
    }
}

/// Copies `len` bytes from `src + src_off` to `dst + dst_off` on the GPU.
/// Clobbers the list's compute root signature and PSO (without changing
/// descriptor heaps). When `sync_dst` is true, issues a post-copy UAV barrier
/// on `dst` and marks the list's UAV state dirty.
pub(crate) fn copy_uav_to_uav(
    list: &HostList,
    src: &ID3D12Resource,
    src_off: u64,
    dst: &ID3D12Resource,
    dst_off: u64,
    len: u64,
    sync_dst: bool,
) -> bool {
    if len == 0 || !len.is_multiple_of(4) || !src_off.is_multiple_of(4) || !dst_off.is_multiple_of(4) {
        return false;
    }
    let Some(pass) = pass() else {
        return false;
    };
    // SAFETY: live D3D12 buffer resources.
    let (src_gpu, dst_gpu) = unsafe { (src.GetGPUVirtualAddress(), dst.GetGPUVirtualAddress()) };
    if !src_gpu.is_multiple_of(4) || !dst_gpu.is_multiple_of(4) {
        return false;
    }
    list.keep(src);
    list.keep(dst);
    let scoped = crate::host::scoped_barriers();
    let mut pre: [D3D12_RESOURCE_BARRIER; 2] =
        std::array::from_fn(|_| D3D12_RESOURCE_BARRIER::default());
    let mut pre_len = 0usize;
    if scoped {
        if list.need_clamp_src_sync(src) {
            pre[pre_len] = crate::host::uav_barrier(Some(src));
            pre_len += 1;
        }
        if sync_dst && dst.as_raw() != src.as_raw() && list.is_uav_dirty() {
            pre[pre_len] = crate::host::uav_barrier(Some(dst));
            pre_len += 1;
        }
    } else if list.is_uav_dirty() {
        pre[0] = crate::host::uav_barrier(None);
        pre_len = 1;
    }
    if pre_len > 0 {
        // SAFETY: an open list and live kept resources.
        unsafe { list.list.Barred(&pre[..pre_len]) };
    }
    record_copy(pass, &list.list, src_gpu, src_off, dst_gpu, dst_off, len);
    if sync_dst {
        let post = crate::host::uav_barrier(scoped.then_some(dst));
        // SAFETY: an open list and live kept destination resource.
        unsafe { list.list.Barred(&[post]) };
        list.mark_uav_dirty();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

    struct WarpHarness {
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        allocator: ID3D12CommandAllocator,
        list: ID3D12GraphicsCommandList,
        fence: ID3D12Fence,
        submitted: u64,
        event: HANDLE,
        pass: Pass,
    }

    impl WarpHarness {
        fn new() -> Option<Self> {
            // SAFETY: standard DXGI WARP device initialization for tests.
            unsafe {
                let factory: IDXGIFactory4 =
                    CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
                let adapter: IDXGIAdapter = factory.EnumWarpAdapter().ok()?;
                let desc = adapter.cast::<IDXGIAdapter1>().ok()?.GetDesc1().ok()?;
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                    return None;
                }
                let mut device: Option<ID3D12Device> = None;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
                let device = device?;
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                        ..Default::default()
                    })
                    .ok()?;
                let allocator: ID3D12CommandAllocator = device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .ok()?;
                let list: ID3D12GraphicsCommandList = device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                    .ok()?;
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
                let event = CreateEventW(None, false, false, None).ok()?;
                let pass = make(&device).expect("gpu_copy shader must compile on WARP");
                Some(Self {
                    device,
                    queue,
                    allocator,
                    list,
                    fence,
                    submitted: 0,
                    event,
                    pass,
                })
            }
        }

        fn shared_buffer(&self, size: u64) -> (ID3D12Resource, *mut u8, u64) {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size.max(4),
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut buffer: Option<ID3D12Resource> = None;
            let mut data = std::ptr::null_mut();
            // SAFETY: plain buffer creation and persistent CPU mapping.
            unsafe {
                self.device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut buffer,
                    )
                    .unwrap();
                let buffer = buffer.unwrap();
                buffer.Map(0, None, Some(&mut data)).unwrap();
                let gpu = buffer.GetGPUVirtualAddress();
                (buffer, data.cast(), gpu)
            }
        }

        fn submit_and_wait(&mut self) {
            // SAFETY: open list and live queue/fence/event.
            unsafe {
                self.list.Close().unwrap();
                self.queue.ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
                self.submitted += 1;
                self.queue.Signal(&self.fence, self.submitted).unwrap();
                if self.fence.GetCompletedValue() < self.submitted {
                    self.fence.SetEventOnCompletion(self.submitted, self.event).unwrap();
                    WaitForSingleObject(self.event, INFINITE);
                }
                self.allocator.Reset().unwrap();
                self.list.Reset(&self.allocator, None).unwrap();
            }
        }
    }

    #[test]
    fn gpu_copy_shader_builds() {
        if host().is_none() {
            return;
        }
        assert!(pass().is_some());
    }

    #[test]
    fn warp_gpu_copy_handles_unaligned_cbv_and_multi_group_buffer() {
        let Some(mut warp) = WarpHarness::new() else {
            return;
        };
        let (_src_buf, src, src_gpu) = warp.shared_buffer(0x8000);
        let (dst_buf, dst, dst_gpu) = warp.shared_buffer(0x8000);
        let mut expected = vec![0u8; 0x8000];
        for (i, b) in expected.iter_mut().enumerate() {
            *b = ((i * 73) ^ (i >> 4)) as u8;
        }
        // SAFETY: mapped test buffers of size 0x8000.
        unsafe {
            std::ptr::copy_nonoverlapping(expected.as_ptr(), src, 0x8000);
            std::ptr::write_bytes(dst, 0xCC, 0x8000);
        }

        // Unaligned 0x1e0 copy from +0x10 into +0x100 (matching CBV copy case).
        record_copy(&warp.pass, &warp.list, src_gpu, 0x10, dst_gpu, 0x100, 0x1e0);
        // Multi-group 0x5000 copy from +0x1004 into +0x2008.
        // SAFETY: open list and live UAV buffer.
        unsafe { warp.list.Barred(&[crate::host::uav_barrier(Some(&dst_buf))]) };
        record_copy(
            &warp.pass,
            &warp.list,
            src_gpu,
            0x1004,
            dst_gpu,
            0x2008,
            0x5000,
        );
        warp.submit_and_wait();

        // SAFETY: GPU completed; inspect mapped destination buffer.
        let got = unsafe { std::slice::from_raw_parts(dst.cast_const(), 0x8000) };
        assert_eq!(&got[0x100..0x100 + 0x1e0], &expected[0x10..0x10 + 0x1e0]);
        assert_eq!(got[0x100 + 0x1e0], 0xCC);
        assert_eq!(
            &got[0x2008..0x2008 + 0x5000],
            &expected[0x1004..0x1004 + 0x5000]
        );
        assert_eq!(got[0x2008 + 0x5000], 0xCC);
    }
}

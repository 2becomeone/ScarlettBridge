# Diagnostic report: four questions (no code edited)

Written 2026-11-25 from data already on disk. Baseline for every number: the
default "speed set" launch, first gameplay room, standing still
(`handoff_log.md` section 1). Middle of 14 default launches: frame 272 ms,
CPU preparing 85 ms, GPU 172 ms; launch-to-launch noise 12 ms.

## What the data is, and what is missing

| Asked for | What exists in the workspace |
|---|---|
| Run logs run36 to run47 | Yes: `logs/run36.log` … `logs/run47.log`, frame pictures in `logs/<run>/` |
| Per-command GPU time | Yes: run41 (timing mode), read with `scripts/timing.py` |
| One frame's full command list | Yes: `logs/run40/frame-1335-ops.txt` (65,067 lines, one frame) |
| Which game function issues each draw | Yes: run42 (tracer), read with `scripts/callers.py` |
| Ghidra decompilations | Yes: 39 functions in `logs/look/*.c` |
| Render-target dump | Yes, one: `logs/run26/frame-1700-*.png` (89 targets, an older launch with bad walls) |
| **RenderDoc captures** | **None.** No `.rdc` file exists here or in the data folder |
| **Sampling-profiler output** | **None** on disk |

So item 2 is built from the command list, the timing run and the tracer run,
not from RenderDoc. Where that leaves a gap, it is marked.

---

## 1. CPU texture decompression

**Status: RULED OUT** as a per-frame cost.

**What the logs show (run47, per frame, gameplay):**

- All texture work together: 2.0 to 6.9 ms of the 85 ms preparing. The line
  reads "textures 2.0–6.9 ms, 4.8–30 MB" and "texture refreshes per frame,
  all threads: 2.7–7.1 ms … the rest is reading, hashing and detiling".
- 16.8 to 20.8 MB of texture memory is hashed per frame to find changes;
  0.0 to 0.2 MB of it changed. 8 to 11 uploads recorded, 343 to 345 left out
  as unchanged.
- Streaming adds about 100 to 320 small textures (1 to 16 MB) per 20 frames.

**Where decompression really is:** BCPack and zlib are decoded in software,
but in the DirectStorage stand-in (`victory-hle/src/modules/dstorage.rs`,
decoder in `victory-formats/src/bcpack.rs`), on 24 worker threads, once per
file read. It is not on the submit thread and not repeated per frame. Detiling
(`victory-gpu/src/texture.rs` `detile`, line 849) runs once per upload.

**What the ~30 ms really is:** write detection on buffers, not textures.
GetWriteWatch answered 309 calls in 2.6 ms and refused 5,522 calls in 9.4 ms,
page guards 19.0 ms, re-copying stale ranges 15.5 ms. Buffer copies are
another 43 ms for 125 MB.

**One gap, stated once:** the decoder's own counter (MB unpacked, busy
workers) is logged at debug level, and every run used info level, so there is
no direct BCPack number for gameplay. The frame budget leaves no room for it
to be large. One run with debug logging for the storage module would close it.

**Fix options:**

| Option | Expected saving | Risk |
|---|---|---|
| Nothing for decompression | 0 ms; it is not in the frame | none |
| Stop hashing unchanged textures (watch them instead of hashing 17–21 MB) | 2 to 4 ms CPU | low |
| The real target here is write detection, see `handoff_log.md` section 3 | up to ~30 ms CPU | medium |

---

## 2. GPU pipeline: pass order, the ~47 ms compute block, the lighting faults

**Status: VERIFIED** for pass order and where the time goes.
**NEEDS ONE TARGETED MEASUREMENT** for the bright scene / black shadows.

### 2a. Pass order (run40 frame 1335: 16 submissions, 34 command lists)

The game renders at **2560x1440 and upscales to 3840x2160**, although the
window is 1280x720. This was not written down before.

| # | Pass | What runs | Targets |
|---|---|---|---|
| 1 | Skinning, culling, depth prepass, shadow cascades | 671 `ped_skinning_cs` and ~97 `bvh_skinning` dispatches, `meshlet_culling` (27 direct + 143 indirect), then position-only mesh draws; 7,932 texture upload steps ride in this list | depth 2560x1440 |
| 2 | G-buffer | `MS_VS_TransformD` x160, `MS_VS_PedTransformPreSkinD`, skinned variants | 6 targets 2560x1440 + depth |
| 3 | Particles pre-pass | `ptx_prerender` | none |
| 4–8 | Lighting compute | `indirect_light_probes`, `shader_binning_utils`, `indirect_diffuse_lighting`, `sr_tracing`, `sr_denoising`, `tiled_lighting`, `shadowmask` | compute only |
| 9–10 | Tiled lighting draw | `VS_TiledLighting` x192, spot light, `subsurfacescatter` | HDR 2560x1440 |
| 12–16 | Alpha prepass, sky and fog, forward | `scattering_transmittance_system` x80+, `sky_dome`, `MS_VS_Transform` | HDR 2560x1440 |
| 17–20 | Transparency | `alphaResolve` x26, transmission draws, `WindNew` | HDR |
| 22–27 | Post | TAA, depth of field, autofocus, `hair_resolve`, lens flares, `avgLuminanceCompute` (exposure), bloom, `postfx_lut`, bilateral grid | 320x180 … 2560x1440 |
| 28–34 | Composite, upscale, UI | `VS_TAA2_SpatialUpscale`, blits | 3840x2160 |

### 2b. Where the GPU time goes (run41, 165 ms of commands per frame)

- 104.6 ms in 4,308 single-record indirect mesh draws (about 24 µs each).
- 47.0 ms in 3,371 compute dispatches.
- 7.5 ms direct mesh, 2.4 ms alias copies, under 2 ms each for the rest.

The 47 ms compute block is not one thing. About 30 ms is a handful of
full-screen passes:

| Program | ms | Dispatches |
|---|---|---|
| `shadowmask` (checkerboard 6.1, hair-only 2.7) | 8.7 | 2 |
| `indirect_light_probes` (allocation requests 4.5, alpha schedule 1.6, gather 1.4) | 7.6 | 3 |
| `indirect_diffuse_lighting` (screen-probe ray binning) | 3.2 | 2 |
| `deferred_tiled` (depth processing) | 2.3 | 1 |
| `bvh_skinning` | 1.9 | 102 |
| `weathering`, `cascadeshadows_rendering`, `tiled_lighting`, `sr_tracing`, sky | 1.0–1.5 each | 1 each |

The other ~17 ms is about 3,200 tiny dispatches at roughly 5 µs each. Hair
programs are each under 2 ms since run35; hair is not the cost any more.

### 2c. Where that block lives in the game binary (image base 0x140000000)

From the run42 tracer stacks:

| Calls per frame | Game function chain | What it is |
|---|---|---|
| 1,531 dispatch | `f4e80070 < f4e7f410 < fd3ac70` (9 call sites inside `f4e80070`, a 210 KB function) | Matches `compute_graph_ops` 1,241 + the `smh_*` hair programs 289 = 1,530 in the command list: the compute-graph runner (hair and cloth simulation) |
| 1,144 dispatch | `f2951a0`, called from `f3260db0 < f16ef290` and `f2bd… < f3295c10 < fc02540` | By count, skinning (`ped_skinning_cs`, `bvh_skinning`) and per-object passes |
| 591 dispatch | `f4e3cdd0 < f27c2270 < fc02540` and `< f1353d50` | Not matched to a program family |
| 729 indirect dispatch | `f248ca90` (360 from `f3594a70 < f359a320`, all empty) | Culling and lighting passes sized by the GPU |

The first row's match is by count and is exact; rows two and three are by
count and approximate. The tracer did not record which shader each stack
used, so the big lighting passes (shadowmask, light probes) are not pinned to
one function yet.

### 2d. Bright scene / black shadows

The latest picture (`logs/run47/frame-1845.png`): outdoors through the window
is bright and hazy, the room's shadowed side is near black.

What is certain is that these parts of the lighting never run:

| What is missing | Per frame | Why |
|---|---|---|
| All ray-tracing hit shading (`CS_RaytracingResolve`, ~1,000 programs) | 636 dispatches dropped | Left out on purpose (`pipeline/make.rs`, `without_structures`); needs `VICTORY_RT_RESOLVE=1` |
| The ray-tracing structure builder | 335 dispatches dropped | Off by default (`pipeline.rs` `builder_runs`); needs `VICTORY_BVH_BUILDER=1`. It was turned off after it corrupted memory |
| `sr_tracing:CS_Tiling_Generate_Opaque` | 1 | Host refuses the pipeline (0x80070057) |
| `cascadeshadows_rendering:CS_ShadowRenderTiledCascadesAlphaCBPPPC` | 1 | Does not translate (lane mask) |
| `alphaResolve:CS_AlphTransmissionPrefilterMip` | 1 | Host refuses the pipeline |
| `vfx_triangleClip` (2 programs), `GpuParticleUpdate:CS_Visibility` | 1 each | Host refuses the pipeline |
| Buffer views left null | 2,256–2,336 | Host would refuse them (raw, or not on an element boundary) |
| Draws with at least one null descriptor slot | 1,359 of 9,706 | Seen in the run40 command list |

The likely chain: with no ray-traced bounce light, shadowed surfaces get no
indirect light and go black; the average-luminance pass then sees a darker
frame and raises exposure, which blows out what the sun does reach. That
fits the picture, but **it is not proven**: nothing on disk shows the
indirect-light target or the exposure value.

Ruled out as the cause: the descriptor heap cap. The host heap is capped at
1,000,000 slots (the game asked for 1,245,184), but the highest slot any draw
used in the captured frame is 724,984.

**The one measurement:** one launch with the render-target dump (as in run26)
at a gameplay frame, then read three targets: the indirect-diffuse output,
the shadow mask, and the exposure target. If indirect diffuse is black, the
chain above is confirmed.

**Fix options:**

| Option | Expected effect | Risk |
|---|---|---|
| Render at a lower internal size (the game picks 1440p→4K). Only the ~30 ms of full-screen compute and pixel fill scale with it | Estimate 10 to 15 ms GPU; needs one test | low to medium; depends on how the size is chosen, not yet looked at |
| Feed a fixed fallback for indirect light where ray results are missing | 0 ms; picture only | low |
| Fix the two host-refused lighting pipelines (`sr_tracing` opaque tiling, alpha prefilter) | 0 ms; picture only | low |
| Translate the alpha cascade shadow shader (lane-mask case) | 0 ms; picture only | medium |
| Turn the ray-tracing builder and hit shading back on | **costs** GPU time (971 more dispatches) and ~1,000 slow compiles | high; it was switched off for corrupting memory |

---

## 3. The ~1,150 empty draws

**Status: VERIFIED.** The cause is known; "dropping" them saves almost nothing.

**Exact cause:** GPU-side culling in the engine. They are not
`IndexCount == 0` or `InstanceCount == 0` draws. Each is an `ExecuteIndirect`
of **one mesh-dispatch record** (the layer's kind 10) whose first field, the
thread-group count, is 0.

- The game culls with compute passes (`meshlet_culling`, `InstanceCulling`),
  which write each model part's count into an argument buffer that rotates
  over 3 frames.
- It then issues one single-record indirect mesh draw per model part,
  culled or not: 2,446 per frame from `f4e33e10 < f325b4f0 < f55e50`, and
  1,269 from `f555e800 < f6b210 < f4ebd630`.
- Counted on the card by the layer's clamp pass (run44, windows off):
  3,046 mesh records per frame, 1,898 ask for something, **1,148 ask for
  nothing**. Of 291 indirect dispatch records, 115 run anything.

**Why the CPU cannot drop them:** the count is written by the GPU after the
CPU has recorded the draw. The copy in game memory at record time is stale
and says 89% are empty, which is wrong. Dropping on that would remove real
geometry.

**Why dropping would not help anyway:** an empty mesh dispatch costs about
0.008 µs on this card (`bench/results.txt`, test B2z). What costs is what the
layer wraps around **every** record, empty or not:

- `victory-gpu/src/draw.rs:2330` `execute_indirect` is the hook.
- Lines 2486–2492 call the clamp (`indirect::bound`, `bound_ahead`,
  `bound_split`): two resource barriers, a compute dispatch that copies the
  record into a scratch buffer with the counts capped, and a transition back
  (`indirect.rs`, `record_clamp_as`).
- Line 2541 then runs `ExecuteIndirect` on the scratch copy; line 2554
  releases it.
- Bench cost of that wrapping: 3.5 µs per draw bare (test B5); in the real
  frame the indirect mesh draws average about 24 µs.

**Fix options (all inside the kind-10, one-record, no-count-buffer branch;
direct draws, indexed draws, dispatches and count-buffer draws keep today's
path, so valid indirect draws are untouched):**

| Option | Expected saving | Risk |
|---|---|---|
| A. Repeat windows off against on, 3 launches each. One launch each so far: off was 252.6 ms frame / 148.5 GPU, on was 268.7 / 170.7 | up to 16–22 ms if it repeats; today within 2x noise | none, it is an environment switch |
| B. Clamp each argument buffer once per frame, right after the culling pass writes it, instead of once per draw | estimate 10 to 30 ms GPU (removes ~3,000 dispatches and ~6,000 barriers) | medium; must know when the buffer was last written |
| C. Skip the clamp for mesh records and hand the game's buffer straight to the card | estimate 10 to 35 ms GPU | higher; one bad count (above 65,535) can lose the device, which is what the clamp guards |
| D. Drop records the clamp finds empty | about 0 ms | pointless |

---

## 4. Pipeline (PSO) compile waits

**Status: RULED OUT** as a per-frame loop. Waits happen only at first sight.

**What the logs show:**

- `VICTORY_PIPELINE_WAIT_MS` is not set by the launcher; the default budget
  of 500 ms per frame applies.
- In steady gameplay every frame line reads "0.0 ms waiting for pipelines"
  and "0 being made".
- Blocks of 20 frames with any wait, whole run: run36 2 of 44, run40 0 of 48,
  run43 2 of 50, run44 4 of 50, run46 0 of 55, run47 4 of 54. The large ones
  (442, 201, 158 ms per frame) all sit within about 15 s of the world
  appearing. One late one: 26.7 ms in run44, three minutes in.
- The pipeline library is loaded from disk (659 MB, 2,876 pipelines started
  early) and its last save wrote 0 MB, so nothing new is being compiled.

**Why failed shaders do not loop:** `pipeline/make.rs` stores each result in
a write-once cell. A pipeline the host refuses, or a shader that does not
translate, is set to "none" once and never tried again. Its draws are dropped
at `draw.rs:2354` before any other work, at no wait cost.

**The permanent failures (run47), none of them retried:**

| Kind | Programs |
|---|---|
| Host refuses, 0x80070057 | `vfx_triangleClip:CS_DefragHeap_ComputeRelocations`, `vfx_triangleClip:CS_CollectTriangles_Meshlets`, `sr_tracing:CS_Tiling_Generate_Opaque`, `alphaResolve:CS_AlphTransmissionPrefilterMip`, `GpuParticleUpdate:CS_Visibility`, `MSNC_VS_WindshieldWiperMask` + its pixel shader |
| Does not translate | `cascadeshadows_rendering:CS_ShadowRenderTiledCascadesAlphaCBPPPC`, `deferred_tiled:CS_WaterTransmittanceOpticalDepthProcessing`, `water_shading:CS_TransmissionVolumetrics_Tiled` (2), `ShallowWaterSim:CS_MinTimestepReduce`, `PS_PuddleDetect` (2), `PS_DeferredTextured` (2), 2 unnamed pixel shaders |
| Left out on purpose | ~1,000 `CS_RaytracingResolve` programs; the ray-tracing structure builder |

No ray-tracing or lighting shader is timing out. The ray-tracing ones are
never compiled at all.

**Also seen, not explained yet:** at start-up the game calls two pipeline
creation methods the layer does not implement (device slots 0x1c8, at least
16,384 calls, and 0x218, at least 2,048 calls). The game goes without those
pipelines. In this scene the per-frame drops are fully accounted for without
them (335 builder + 5 failing compute = 340), so they are not drawn here.

**Fix options:**

| Option | Expected saving | Risk |
|---|---|---|
| Nothing for frame time | 0 ms; there is no per-frame wait | none |
| Raise the loading allowance to hide the hitch at world load | a few stalled frames once per launch | low |
| Fix the failures above | 0 ms; picture only (see item 2) | low to medium |

---

## Ranked actions

Highest saving with lowest picture risk first. Savings marked "estimate" are
not measured.

| Rank | Action | Item | Expected saving per frame | Picture risk | Proof needed first |
|---|---|---|---|---|---|
| 1 | Repeat read-ahead windows off vs on, 3 launches each | 3 | up to 16–22 ms GPU | none | this is the proof |
| 2 | Clamp each argument buffer once per frame instead of per draw | 3 | 10–30 ms GPU, estimate | medium | bench it bare first (`bench/`) |
| 3 | Cut write detection on buffers (refused GetWriteWatch calls, guards, stale copies) | 1 | up to ~30 ms CPU | medium | already measured, runs 46–48 |
| 4 | Lower the internal render size (now 1440p→4K) | 2 | 10–15 ms GPU, estimate | low to medium | one launch |
| 5 | Stop hashing unchanged textures | 1 | 2–4 ms CPU | low | none |
| 6 | Dump render targets once and read indirect light, shadow mask, exposure | 2 | 0 ms; settles the lighting fault | none | this is the proof |
| 7 | Fix the two host-refused lighting pipelines and the alpha cascade shader | 2, 4 | 0 ms; picture only | low to medium | rank 6 |
| 8 | Skip the clamp for mesh records | 3 | 10–35 ms GPU, estimate | high (device loss) | rank 2 failing |
| 9 | Turn ray tracing back on | 2 | costs time | high (memory corruption seen) | rank 6 |
| — | Texture decompression work | 1 | 0 | — | ruled out |
| — | Pipeline wait tuning | 4 | 0 | — | ruled out |
| — | Dropping empty draws on the CPU | 3 | 0, and breaks geometry | — | ruled out |

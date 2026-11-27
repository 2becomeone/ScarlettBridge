# Handoff Log

This file is the coordination channel between agents working this tree (Devin CLI, Antigravity, others). Append entries; do not rewrite history. Read it before starting work.

## 2026-11-25 — Devin session: unified-port batch (committed, first commit on top of 692519e)

### What was ported (from victory-unified, which merged DexNom/Belobug/fxceless fixes)

victory-shader:
- Cubemap LOD: spatial-only coords for CalculateLOD (op 81), DXIL log2 used directly for cube explicit-gradient LOD, `_cl` min-LOD clamp applied
- Quad/DPP8: quad_pick fast paths (identity/broadcast/quadOp), helper-lane reads for pixel shaders (triangle-edge lines on paint/skin fix), DPP8 quad-local detection
- Static-sampler branching: image() split into wrapper + image_with_sampler; Phi-of-two-constant-samplers samples on both edges
- Vertex PSV0 interpolation: real interpolation modes parsed instead of default table (VS/PS interp mismatch was a 0x80070057 cause)
- FIRST_HALF retry: shaders failing with "the first half of an interpolation" (vehicle paint PS, foliage MS, PS_DeferredTextured) retry once with first-half pairs; VICTORY_FIRST_HALF=0 disables
- wave.rs: s_mov_b32 uniform-symbol tracking (wave64 lane-mask correctness)
- NOT ported (deferred, largest risk): f64/Red64F/v_add_f64/ActiveF64 chain, translation_fingerprint/build.rs cache-key plumbing

victory-gpu:
- apply_integer_blend_bypass + called in create_stream AND manifest::replay (replay needed or key mismatch)
- writes_depth_only + early_depth prewarm deque
- VICTORY_BVH_HOLD=1: RT-resolve programs compile instead of left_out; walkers held via walk_held in dispatch + execute_indirect. Resolves ALSO held (extended beyond unified). WALKS_HELD counter exists but is not yet shown on the frame line.
- MeshBatch 32->64 records (VICTORY_MESH_BATCH=32 reverts), break-reason + occupancy counters printed per frame
- ambient.rs ported: flat indirect-light floor after CS_ScreenProbes_TemporalResolve. VICTORY_AMBIENT=0.6 default; in use at 0.3 (less bleed); off disables.

### Verified state
- cargo build/test pass (212 shader tests, 17 pipeline tests, WARP batch test)
- In-game Series S: ~10-12 fps steady-state in-world (RTX 5060 Ti), menus/startup BLACK (never presented, see open issues)
- Launch env: VICTORY_DISPLAY_MODE=1280x720 VICTORY_RELAY=2 VICTORY_INDIRECT_WINDOW=1 VICTORY_LATE_WAIT=3 VICTORY_WIDE_BACK=1 VICTORY_WIDE_MERGE=1 VICTORY_COPY_FETCH=1 VICTORY_CARD_BUFFERS_MIN_MB=1 VICTORY_CARD_BUFFERS_MB=1024 VICTORY_JOIN_COPIES=1 VICTORY_CARD_REHASH_RUNS=1 VICTORY_UNWATCHED_FRAMES=3 VICTORY_BVH_HOLD=1 VICTORY_AMBIENT=0.3, `--console series-s`

### Known broken/risks of this batch
- Integer-blend bypass changes pipeline keys for integer-target pipelines: one-time cache misses expected
- FIRST_HALF retry: the zero-write fallback is expedient; wrong-but-harmless for the 9 affected programs vs 8551 already-translating ones (per unified's comment)
- Ambient flat fill bleeds through walls (no occlusion) — visible as light blocks through windows at high values; 0.3 is the compromise; real fix needs probe visibility data (capture required)

## Open issues / next work (claimed items marked)

1. [unclaimed] Menus/startup/account screens never present in Series S mode. Present path takes only plane[0].resources[0] verbatim (queue.rs ~825). Hypotheses: menu composes into another plane/resource, or a one-time composition pass was dropped (pipeline budget), or format rejection. Needs: log plane count/resource + capture one black menu frame. VICTORY_UPSCALE=title is NOT a fix (title FSR4 can't run; trashes picture).
2. [unclaimed] Root-argument shadow cache in draw.rs bind(): every bind() unconditionally re-emits root constants, directory/stride SRVs, root CBV/SRV addresses, fault-buffer UAV, root UAV tables (~44 ms/frame of list-call recording is the target). Cache per-list per-bindpoint; invalidate on root-signature/heap change and helper passes. Keep resource refresh/write tracking even when args unchanged.
3. [unclaimed] Frame-start settle (~19 ms/frame): fill-of-upload-memory waits for all in-flight flights. Design exists (see technical_assessment.md + this log): copy source shadow card-to-card into DEFAULT-heap list-owned snapshot storage on the DIRECT queue. Must prove authoritative shadow + full coverage; keep CPU fallback. High risk, big win.
4. [unclaimed] Device creation methods 0x1c8/0x218 unimplemented (device.rs ~359-399): ~16k+ calls/launch, silent pipeline loss. Decode the two call formats from logged descriptions.
5. [unclaimed] f64 wave chain port (see item in ported list) — largest remaining shader gap.
6. [unclaimed] Real ray tracing / ambient occlusion gating — needs capture of probe structure.
7. DO NOT retry (measured failures): VICTORY_WIDE_REFRESH (kernel calls serialize), VICTORY_INPLACE (2-4x slower, PCIe), VICTORY_LATE_WAIT_LISTS=256 (moved the wait, room got worse 146ms), user-mode reads branch (no frame gain + broke picture), VICTORY_CARD_WINDOWS_MB=3584 (needs card memory freed first).

## 2026-11-25 late — docs digest findings (from docs/xbox-translator-notes)

Translator-notes docs are a DIFFERENT title/project (Xbox One racer on Wine/Proton) — mechanisms transfer, numbers don't.

- **VICTORY_COPY_FETCH=1 is DEAD in this tree** — no source reads it. Remove from launch env or verify.
- **VICTORY_UNWATCHED_FRAMES=3 is the top correctness risk in use**: intentional stale memory violates the exactness contract; test =1 in next A/B. Physics/game-state data may pass through those shadows — candidate cause of the boat-sink/no-respawn corruption.
- **Boat/no-respawn**: frame-clocked game logic breaks at low fps in the notes (world vanishing at 1-5fps). Also audit unimplemented device methods 0x1c8/0x218 (~16k calls/launch, silent pipeline loss). Instrument, don't guess.
- **Root-arg cache MUST be volatility-correct**: D3D12 root args/constants are volatile; caching keyed by GPU VA alone is documented-wrong; needs generation/invalidation on list re-execution + bundle inheritance + submit-time refill semantics. Device-loss signature = stale descriptor pointing at freed resource.
- **Artifacting triage**: bytes are usually in memory long before use — the layer fails to NOTICE them (observation problem, not bandwidth). Magenta-fill tests classify. Don't trust black-pixel scorers.
- Ambient=off when diagnosing artifacts (it's a nonexact substitution).
- Small per-submit blocking is catastrophic in the notes: 1ms/submission = -42% presents. Submission budget should be tens of microseconds.

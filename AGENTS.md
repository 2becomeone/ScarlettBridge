# Working on VIctory

Read `technical_assessment.md` and `handoff_log.md` first. The benchmark scripts and handoff live in this repository. VIctory source and its local `main` branch live in the separate `victory/` checkout. Keep commits local. Never run `git push` in these checkouts and never add a remote to them.

Merge every verified improvement into the appropriate local integration branch, including FPS and latency gains and fixes for missing or incorrect graphics. For VIctory, that branch is `victory/main`. Apply the checks below, record the evidence, and verify the merged build. Investigate any new visual or stability regression before merging. Preserve failed and inconclusive results in the handoff.

Use subagents whenever parallel work can speed up progress. Give each one a distinct question or set of files, such as analyzing GPU timings, reviewing a proposed fix, or inspecting screenshots. Coordinate edits and have one agent manage builds and game runs on this PC so benchmark timings remain comparable.

## Keep test runs short

The user watches every run, so iterate fast. Use `scripts/quick-run.sh <fresh-name> [seconds-in-room] [hard-limit]` for everyday tries. It launches exactly as `scripts/run-victory.sh` does (same environment switches, `VICTORY_EXE`, `RENDERDOC=0`), watches the frame lines, and ends the game about 25 seconds after the prison room is reached. A try takes about 2 minutes instead of 5.5. Loading artwork takes the first 50 seconds of every launch at a locked 30 fps and cannot be skipped.

- `python scripts/sheet.py logs/<name> <out.png> <first-frame> <last-frame> [columns] [tile-width]` makes one contact sheet of the captured frames. Look at it after every run. A faster run with a wrong picture is a failure.
- `python scripts/span.py logs/<name>.log <first-frame> <last-frame>` lists the frame-time samples between two captured frames. Frame numbers of a shot differ between launches, so match shots by picture.
- Read a run in progress from `logs/<name>.raw.log` with `grep -a`. `logs/<name>.log` appears when the run ends.
- Use the full two-baselines, one-cold, two-candidates comparison only before merging into `victory/main`. For a first look, one quick run and its sheet are enough.
- Test one half of a change at a time with an environment switch before building twice. New changes should come with a switch that turns them off.

## Where things stand and what to do next (end of 2026-11-25)

### Evening of 2026-11-25: kernel trace, the `user-mode-reads` trial, and what the frame really waits for

Read this before the rest of this section. Section 9 of `handoff_log.md` has the numbers.

- **Trap, fixed:** `scripts/run-victory.sh` starts with the capture tools unless `RENDERDOC=0`, and they double the frame time (room 215-240 ms on main). `scripts/quick-run.sh` now sets `RENDERDOC=0` itself. Runs `ur_try1`, `ur_try2`, `ur_try3` and `ur_base1` were made with the tools on and say nothing about speed. `scripts/room.sh <run>` prints a run's last frame lines and says whether RenderDoc files are in its folder. Check that line.
- **Less work on the submitting thread does not shorten the frame on the 5060 Ti.** Branch `user-mode-reads` (worktree `.worktrees/user-reads`, `1639615`, build in its `target/diag`) took that thread's time in submissions from 28 ms user + 41 ms kernel to 30 + 12, preparing from 70 to 45-48 ms, copies from 38 to 19-20 ms. The room stayed at 111-114 ms (`ur_c1`; main was 102-114 in `wr_cold` and 100-120 in `etw1`). The thread now waits 48-49 ms a frame for the card instead of 23-30.
- **What the frame is made of now:** the card works about 77 ms of each room frame and has nothing queued for 35-40 ms. The frame is the sum. Once a frame a settle for "title memory read (a fill of upload memory)" waits until everything in the air has landed, so the card finishes frame N before the first submission of frame N+1 is prepared, and it idles while the title records (44 ms of list calls on each of five threads). A second settle comes from the cap of 128 lists in the air (38.6 ms of waiting a frame in `ur_c1`). `VICTORY_LATE_WAIT_LISTS=256` removed that one and the wait moved to the title-memory-read settle (59.3 ms, `ur_c2`, room 146-148 ms with 6,000 draws). Do not raise the cap again.
- **So the next gains are, in order:** (1) the card's own 77 ms, of which the title's lists were 45-54 ms and ours 17-19 ms in the last timing run: no CPU change gets under it, and 30 fps needs it under 33 ms; (2) the title-memory-read settle, so that the card works on frame N while the title records frame N+1 (step 4 below); (3) the 44 ms of list calls per recording thread, 39,000 calls a frame at 5.5 microseconds each.
- **The branch is not merged and breaks the picture in two ways.** With everything on, the diner has black blocks and black slashes and loses its lighting (`ur_c1`, `ur_c2`; sheets `logs/ur_c1_sheet.png`, `logs/ur_c2_sheet.png` against `logs/wr_cold_sheet.png`). With `VICTORY_SKIP_REFUSED=0 VICTORY_ABSENT_TOLD=0` the lighting is right and the main character's hoodie is black with her head floating (`ur_d1`), so the reads or probes without the kernel (`VICTORY_USER_READ`, `VICTORY_USER_PROBE`) lose a texture as well. Neither cause is found. One launch each.
- **The card's 77 ms has no single big item** (timing run `sst1`): 58 ms in 8,020 commands, compute 62% of it (3,192 dispatches of 354 programs 25.8 ms, indirect compute 10.4 ms), indirect mesh draws 10.8 ms, direct mesh draws 5.5 ms. The costliest command is 4.4 ms. Mesh shaders are not the main cost in small-console mode.
- **Tried, one launch, not adopted: `VICTORY_CARD_WINDOWS_MB=3584`** (`cw1`) puts the 3.3 GB of geometry windows on the card instead of PC memory read over the bus. "on the GPU" fell from 23-31 to 13-20 ms, the room ran 102-106 ms against 102-114, and the diner went dark with a black hoodie. The card is full (14.6 of 15.3 GB, 8 GB of it 24,840 host textures), so this needs card memory freed first. Next steps for the card are listed at the end of section 9 of `handoff_log.md`.
- **Kernel trace (ETW) works:** `scripts/quick-run.sh <name> 45 320 & scripts/etw-trace.sh <name>` records the diner and the room with `wpr`. Dump with `xperf -i <etl> -symbols -o <dump.txt> -a dumper -range <t1 us> <t2 us>` and read with `python scripts/etw-stacks.py <dump.txt> <pid> <frame ms> [thread ids]`. The samples carry no call stacks on this Windows build, and the dump's process and thread for system calls are wrong (system-wide counts are right). The graphics kernel showed nothing of note: 52 command packets a frame from the game, 0.5 to 0.9 MB a frame of video memory commitment change, no evictions.

Read this first. It is newer than the list below it and corrects one line there.

The five-run diner comparison for steps 1–3 of the later memory work is
complete. Local `main` is still `692519e`. The combined `watch-journal`
trial at `22a5f84` measured 256.0 and 165.9 ms/frame against 122.9 and
146.8 on main, with new visual differences in the inspected pictures.
The journal took 29–36 ms/frame in the measured candidates. Section 2 of
`handoff_log.md` has the shot numbers, per-change counters and decision.
The follow-up branch `watch-journal-scoped-unmap` at `4e7bc06` is checked
out in `.worktrees/diag-land`. Its build goes in `target/scoped-unmap`
there. The Windows memory tests passed. Its game frame time is unmeasured.

The follow-up on duplicate textures is recorded in section 2 of
`handoff_log.md`. Sending the 53-layer diner texture once instead of four
times saved 0.31 ms of native CPU recording in an isolated 5060 Ti test.
The separate padding-key trial on `texture-upload-once` avoided 27,162
duplicate resource entries but ran at 143.4 ms/frame with a distorted
server's face (`tk_probe1`). The experiment remains unmerged.

- State: `victory/main` is at `692519e`. The launcher runs the smaller console by default (`CONSOLE=series-x` for the other). The earlier `ss_up2` run measured about 100 ms a frame in the cutscene and prison room. The separate `read-free` experiment smeared the picture and remains unmerged.
- Saved pipelines: `ss_4070a` replaced the 5060 Ti's library. `menu_look1` rebuilt it on the 5060 Ti and saved it cleanly (126 MB), but the game was closed before the prison room. The later five-run comparison discarded the changed build's cold run, `sw_cold`.
- **The card is no longer the limit in small-console mode. The one submitting thread is.** Evidence: on the RTX 4070 Ti (`ss_4070a`) the card was 64-67% busy and fetch waits fell from 49 to 21-23 ms, yet the frame stayed at 94-105 ms with 68-80 ms preparing. On the 5060 Ti (`ss_up2`) the card is 74-76% busy with the same frame. Tracy (`tr_ss1`) shows the submitting thread busy 107 of 111 ms. A faster card gains nothing until preparing shrinks. On the 5060 Ti the card becomes the limit again at about 75 ms a frame.
- How one room frame is spent (`tr_ss1`, `python scripts/nest.py logs/tr_ss1_unwrapped.csv 130 1`): 0-20 ms the first submission (13 ms of it `refresh flush`), 21-41 ms a second submission that waits 19 ms for the relay, and only at about 42 ms do the title's five recording threads start. They run until about 93 ms, with one more 15 ms settle in between. The first 42 ms are spent on one thread while the others idle.
- Preparing per frame (`ss_up2`): 65-69 ms. Copies 35-39 ms for 88 MB, of which about 20 ms is asking what changed (21,543 refresh askings over 16 GB, 8.3 GB checked, 99% unchanged), guards 14 ms, the kernel copy (`copy_mapped` uses `ReadProcessMemory`) 10 ms. The thread spends 36 ms a frame in the kernel.

### Earlier plan and results

1. **Tried and failed: `VICTORY_WIDE_REFRESH=1`** (`host.rs` `wide_refresh()`, a submission's buffer refreshes on several threads). Room 100-112 ms with it (`wr_on1`) against 102-111 ms without (`wr_cold`, same build, minutes earlier), preparing 69-74 ms against 69-70. One run each. The submitting thread's own running time in submissions fell from 28 user + 41 kernel ms to 20 + 27, but the wall time did not move. So the refresh work does not run side by side: its Windows calls (`GetWriteWatch`, `VirtualProtect`, `ReadProcessMemory`) wait for each other inside the kernel. **More threads will not help. The calls themselves have to go.** Do not retry this switch or other ways of spreading the same calls over threads.
2. The first `watch-journal` build skipped about 5,000 refused `GetWriteWatch` calls per frame. One run gave preparing −5 ms and was inconclusive. **Do not spend five runs testing it alone.** The interrupted `wj_base1` and `wj_base2` logs are incomplete.
3. Built and tested the shared submission result, fewer guard re-arms and a user-mode copy in `copy_mapped` on top of step 2. The measured branch missed the 12–13 fps estimate in both diner runs and introduced visual defects. See the comparison above.
4. The 19 ms wait at the start of the frame: the settle is for the layer's own read of title memory (a buffer copy or a fill of upload memory out of the heap at `0x18800000`). Doing that copy card to card would remove the read. Skipping the wait (`read-free`) smeared the picture and other settles took its place.
5. Card side, worth about 5-10 ms of card time and nothing on the frame until 1-3 land: `indirect.rs` `MeshBatch` holds 32 records and ends whenever the argument buffer changes, so about 700 safety-check dispatches a frame still interrupt the draws.

Reasoned out, not measured: GPU upload heaps for title memory look unworkable. The runtime remaps the title's pool views many times a frame, the card's memory is 14.6 of 15.3 GB full, and the processor reading card memory is slow.

## What the 2026-11-25 session found

Read this before repeating work. Details and run names are in `handoff_log.md`. The line below about the card being the limit holds for the larger console only.

- The card's memory and the PC's memory are separate, and keeping them in step is a large part of every frame. Sharing memory in place (`VICTORY_INPLACE`) was tried and is 2 to 4 times slower, because the card reads PC memory over the bus. Do not retry it. Resizable BAR is on for both cards and GPU upload heaps are still untried.
- Opening cutscene: 80 to 95 percent of the texture pass was the host creating one committed resource per staging buffer and one per host texture, 1,000 to 2,200 of each per frame at 0.3 to 0.5 ms each. Branch `intro-pooled-memory` (worktree `.worktrees/diag-land`) cuts staging memory from 64 MB upload blocks and places plain textures in 256 MB heaps. `VICTORY_STAGING_POOL=0` and `VICTORY_TEXTURE_HEAPS=0` turn the halves off.
- Trap found on the way: the system counts a heap whole as memory in use. `resource::room()` must subtract the free bytes inside the texture heaps, or the texture pass stops for good once the card looks nine tenths full and every later texture stays black (dark faces and shirts in runs `pool_try1`, `pool_try2`, `pool_heapsonly`).
- Trap: host slots and lists hold the host texture past its `HostTexture`. A placed texture's range may be reused only when the resource's last reference is gone.
- During the cutscene the texture step at submission mostly waits for the runtime's remap lock (`watch.rs` `MAPPING`), which the game's streamer holds for most of each frame. That is the next cost in the intro.
- Prison room: hashing a card copy with 64 threads per piece (branch `card-hash-per-piece-groups`, d8ef24b) took the card's own time for rehashing from 17-19 ms to about 1 ms and for comparing from 13-14 ms to about 5 ms. Frame time went from about 198 ms to about 171 ms over two baselines and two candidates.
- The card remains the limit in the room: the game's own lists take about 65 to 70 ms of card time per frame. Mesh shader draws are the bulk of it. The translated mesh shaders put out up to 128 vertices and 128 primitives per group with up to 20 output vectors per vertex.
- The shader cache has zero misses in the benchmark. Precompiling more shaders does not raise the frame rate.
- Picture differences between launches of one build (walls, wire mesh, posters) existed before this session. Compare against several launches before blaming a change.

## Frame time and FPS

Use the initial in-engine cutscene as the benchmark for all performance work. Pick a recognizable span of the cutscene and use the same start and end shots across runs. Finish the run as soon as that span is complete. Do not wait for the player to take control in the prison room. Menus, loading artwork and playable gameplay are outside the benchmark.

Use RenderDoc as the primary tool for investigating GPU time, stutter and missing graphics. Enable the frame-time CSV recorder only when the user asks for a dump. For each investigation, capture a representative frame of the affected scene. Use the native Windows launcher and the same save, adapter and settings as the timing runs. Verify the scene against its screenshot. Open the capture in RenderDoc and record the event, render target or timing that supports the finding. If capture or replay fails, record the error and the last scene reached.

Build the local capture helper with `python scripts/build-renderdoc.py`. With the diagnostics build, set `RENDERDOC_CAPTURE_FRAME` to a frame expected to land in the chosen cutscene span. Run `scripts/run-victory.sh <fresh-name> <timeout-seconds>` with a timeout suited to that span. Verify the captured shot because scene transition frames vary between launches.

Use separate, uninstrumented launches for FPS comparisons. In Git Bash, set `RENDERDOC=0` for the cold run and all four measured launches. Match the screenshot timestamps to the normal game log and compare frame-time samples entirely within the matched cutscene span. The old room-based `scripts/summary.ps1` defaults select late samples by draw count and do not identify the cutscene. Give every launch a fresh run name.

## Verifying a change

- Change one thing at a time. Use the same save, cutscene span, RTX 5060 Ti, launcher settings and build profile. Build from `victory/` with `cargo build --locked --profile diag -p victory --features diagnostics`. Let a running benchmark finish before editing its launcher. Bash can read the final cleanup commands after the game exits. Section 5 of `handoff_log.md` documents the earlier room benchmark.
- Give each experimental worktree its own Cargo target directory. Check the executable used by the launcher and run a test unique to that change. We observed Cargo reuse the previous worktree's executable even after the dependency file named the new worktree.
- Take two fresh baseline runs. Discard one cold run of the changed build, then take two measured runs over the same cutscene span. Record the inspected screenshots and number of matching frame-time samples. Claim a frame-time gain only when both candidates beat both fresh baselines by more than 12 ms.
- For GPU command costs, run `DRED=1 VICTORY_GPU_TIMING=1` separately and compare with another per-command timing capture. This mode changes how the GPU work runs.
- Capture game-window screenshots throughout every performance investigation, including baseline, candidate and failed runs. The launcher requests startup frames 1, 120 and 600 and then every 15th frame from 900 through 2600. Use `FRAMES` to target the cutscene or a specific symptom. Open the screenshots to confirm the measured shots and check any reported artifact. For failures, inspect the last available screenshot and record if the game exited before it drew a frame.
- On every game launch, place its visible game window in the bottom-right quarter of its monitor's work area. Verify the window bounds, keep the taskbar clear, and preserve keyboard focus.
- Check the same cutscene shots across launches for missing or obscured geometry, lighting changes and visual artifacts. Record differences even when FPS improves. Keep the inspected frame numbers in the local handoff.
- Check the logs for device loss, GPU hangs and dropped draws. Record the build revision, run names, measurements and visual results in section 2 of `handoff_log.md`. Keep captures under the ignored `logs/` directory.

## Local progress records

The launcher records every attempt in `progress_logs/`. Record cutscene comparison outcomes using `scripts/progress.py` and keep the measurements and shot details in the local handoff. For builds, tests and other investigations, use `python scripts/progress.py run <build|test|analysis> -- <command and arguments>` with the path to the script relative to your working directory. The command's exit code determines its record.

Leave interrupted and failed attempts in place. Use the progress logger as the only writer to `progress_logs/`. It generates anonymous file names and writes fixed outcome labels and rounded performance numbers. Keep RenderDoc captures, screenshots and game logs in the ignored run directory under `logs/`. Keep paths, run names, command lines, environment variables and memory dumps out of `progress_logs/`.

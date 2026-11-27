# Why the game is slow on this PC

25 November 2026 · Results through test run 52

**The game runs at about 3.7 frames per second. The RTX 5060 Ti is the main limit.** The usual test took 269 milliseconds per frame. VIctory, the program that runs the Xbox game on Windows, spent about 177 milliseconds per frame waiting for the card in a separate timing test.

Memory fixes could bring that down to **230–245 ms per frame, or about 4.1 to 4.3 frames per second**. The card spends about 42 ms per frame waiting for VIctory, so the memory fixes share that limit.

## What to try first

| Next step | What we know so far |
| --- | --- |
| Test the **indirect window** setting again | Turning it off made one run 16 ms faster per frame. The card itself saved 22 ms. Repeat twice with it on and twice with it off before calling it a win. This needs no code change. |
| Track changed memory as it happens | VIctory checks about 150,000 blocks each frame to find the 210 that changed. Keeping a list and cutting repeated checks could save about 20 to 25 ms of processor work. |
| Split big copies across several cores | One core copies about 124 MB per frame. Using three or four cores could save 12 to 15 ms of processor work. |
| Speed up the safety check before drawing | A cheaper check could save an estimated 5 to 15 ms per frame. |
| Test a smaller picture inside the game | The game draws at 1440p and enlarges to 4K, even in a 720p window. The mode for the smaller Xbox crashes while loading its graphics programs. Fixing that crash would let us test the estimated 9 to 20 ms saving. |
| Copy back only the data the game reads | This is a larger job. It could save 15 to 30 ms per frame within the same 42 ms limit as the other memory fixes. |

With the graphics improvements too, **about 5 frames per second** is a rough target (190–210 ms per frame). Getting much further would take bigger changes to how VIctory sends work to the card.

## Why the picture looks wrong

- **Bright patches** in the saved pictures are sky showing through missing walls. The walls can appear or disappear between launches of the same build.
- **Black shadows** are visible even with the walls drawn. About 16% of that picture was nearly black. Missing ray-traced light is the leading explanation and still needs testing.
- **The ray-tracing test changed neither speed nor lighting.** The switch was on, but the part that prepares the scene for ray tracing still failed to start. Three of its 53 graphics programs failed to translate. Getting those three working would let us test the lighting and may cost some speed.

<details>
<summary>Where the time goes and what has already been tried</summary>

### Where the time goes

The timing tool Tracy measured about 276 ms per frame in the section of run 52 it recorded.

| Work | Time per frame |
| --- | ---: |
| VIctory waiting for the graphics card | 177 ms |
| VIctory working on its main processor core | 96 ms |
| The game's own processor work | 3.5 ms |

Of VIctory's 96 ms, about 36 ms went to finding changed memory, 24 ms to copying it, and the rest to managing and sending work. Faster preparation could save 35–45 ms of work on that core and 20–35 ms overall per frame. VIctory also copies about 64 MB from the card back to the game's memory in eight batches per frame. Those copies already run in the background. Recording the game's roughly 5,000 drawing commands also runs on other cores. That work starts to matter only if the card gets about three times faster.

In a separate test, VIctory's graphics timers measured about 105 ms for 4,300 small drawing commands, 47 ms for 3,400 calculations such as lighting and hair, and 13 ms for everything else. Drawing more objects in one command is the biggest opportunity there, and it requires changes to VIctory's graphics translator. Its translated graphics programs have about 2.4 times as many instructions as the originals. These findings come from VIctory's timers and inspection in Ghidra. There is no RenderDoc capture yet.

### What we can set aside

| Idea | Result |
| --- | --- |
| Unpack textures faster | About 0.3 ms per frame on background cores during steady play. Nearly all of the roughly five seconds of unpacking work happened during loading. |
| Fix shader waits | Across 517 frames of steady play, the game spent zero time building or waiting for graphics programs. Failed programs are tried once. |
| Avoid memory copies | All three versions slowed the game down. The copy they targeted costs only 24 ms. |
| Change memory caching or handle zero-size frees | The memory already uses caching, and zero-size frees never occurred. |
| Combine matching commands or skip empty ones | Only 2 of 3,584 neighboring commands could be combined. About 1,260 of 3,330 commands end up drawing nothing, but the card only knows this at the last moment. Guessing beforehand can make objects vanish. The processor work for these empty commands took about 4 ms on background cores and held up no frames. |
| Shrink the window | The game keeps drawing the same size picture internally. |

</details>

<details>
<summary>Benchmark results and how to repeat the test</summary>

### Key runs

Tests were set for 330 seconds. The camera stayed still in the same room during gameplay. The full run table and setup are in the [handoff log](handoff_log.md).

| Run | Change | Frame time | What happened |
| --- | --- | ---: | --- |
| 43 | Normal settings | 269 ms | Walls and wire mesh missing |
| 44 | Indirect window off (`VICTORY_INDIRECT_WINDOW=0`) | 253 ms | Same picture as run 43 |
| 46 | Normal baseline | 269 ms | Walls missing |
| 49 | Tracy recording | 272 ms | Walls missing |
| 50 | Smaller Xbox mode | — | Crashed loading graphics programs at frame 1280 |
| 51 | Ray-tracing switches on | 277 ms | Walls drawn. Ray tracing still failed to start. |
| 52 | Tracy recording again | 263 ms | Walls missing |

A 12 ms gap can happen between ordinary launches. Runs 46, 49 and 52 fall within that gap, so Tracy caused no measurable slowdown in these comparisons.

### How to compare a change or another build

1. Close the game and let the PC settle. Use the same room and the RTX 5060 Ti. Change one thing at a time.
2. From the project folder, run two fresh baselines in Git Bash.

   ```bash
   scripts/run-victory.sh base1 330
   scripts/run-victory.sh base2 330
   ```

3. Check the baselines in PowerShell with `./scripts/summary.ps1 run46 base1 base2 -Last 8`. Typical ranges are 252–302 ms per frame, 156–196 ms on the card, and 79–93 ms of preparation. If a baseline is outside those ranges, find out why before comparing.
4. Build from the VIctory checkout under test. Run the new build once to warm its caches, then run it twice for the comparison. In the Git Bash example, replace the path with the checkout's actual location.

   ```bash
   cargo build --profile diag -p victory --features diagnostics
   ```

   Return to the project folder for the test runs.

   ```bash
   test_exe='/c/path/to/checkout/target/diag/victory.exe'
   VICTORY_EXE="$test_exe" scripts/run-victory.sh new0 330
   VICTORY_EXE="$test_exe" scripts/run-victory.sh new1 330
   VICTORY_EXE="$test_exe" scripts/run-victory.sh new2 330
   ```

5. Compare in PowerShell with `./scripts/summary.ps1 run46 base1 base2 new1 new2 -Last 8`. **Call it faster only if both new runs beat both baselines by more than 12 ms.**
6. Check the final screenshot in each run's log folder. Look at the walls, window mesh, orange shirt and lettering, posters, and people in the yard. Use several launches to judge a change to the walls because they already vary from run to run.
7. If you need to know what got faster, record each build with Tracy using the [capture script](scripts/run-tracy.sh) and compare the two `_zones_frame.txt` reports. Record the results in the handoff log and commit locally.

### Other build and tool notes

- At the time of this assessment, `Zettrox/ztrx` used game code 40 commits behind this checkout and added a README and launcher. It was reviewed without a test run. Expect similar speed. Its launcher cannot choose the graphics card, so check the first lines of its log. Some timing counters will be blank.
- Tracy 0.14.1 works with the Rust add-on used here. Version 0.15 did not connect. The separate Tracy build had a startup crash that was fixed. These runs measured performance, and the regular benchmark build stayed the same.

</details>

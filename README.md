# ScarlettBridge

ScarlettBridge is an experimental open-source translator for running Xbox
Series X|S x86-64 titles natively on Windows. It executes the title's code
directly, translates its console GPU command and shader model to Direct3D 12,
and implements the operating-system services the title expects.

This repository contains **no game files, keys, firmware, or copyrighted game
data**. You must supply your own lawfully obtained title files at runtime.
ScarlettBridge does not download, decrypt, or provide games.

## Project status

ScarlettBridge is research software, not a stable emulator or compatibility
layer. On the current NVIDIA RTX 5060 Ti development system, the primary test
title reaches in-world gameplay in the smaller-console mode at approximately
9-15 FPS in favorable scenes. Menus, lighting, water, streaming, resource
lifetime, presentation, and long-session stability remain active work. Results
vary substantially by scene, driver, GPU memory pressure, and shader-cache
state.

Do not treat frame rates or completeness claims from community trackers as
verified unless they are backed by a matched scene, settings, hardware, and a
repeatable build.

## Legal and attribution

ScarlettBridge is a derivative fork of
[VIctory](https://github.com/Marvisak/VIctory), with additional publicly
published work reviewed or incorporated from community forks including
`fxceless/victory-fork`, Belobug's VIctory fork, DexNom's VIctory fork,
LooperSalty/AnyXboxX, and others where documented in source comments and the
handoff log.

Upstream and contributor copyright notices are retained. ScarlettBridge is
licensed under the GNU General Public License version 3; see
[`LICENSE`](LICENSE). Because it is a GPL derivative, public distributions of
the program or modified source must also comply with GPLv3.

ScarlettBridge is not affiliated with, endorsed by, or sponsored by Microsoft,
Xbox, Rockstar Games, or Take-Two Interactive. Xbox and related marks are
trademarks of Microsoft. Game titles and related marks belong to their owners.

## Building

Requirements:

- Windows 10/11 x64
- a Direct3D 12 GPU; NVIDIA RTX GPUs are the current development focus
- the Rust toolchain version in `rust-toolchain.toml`
- enough memory and disk space for large shader and pipeline caches

Build:

```powershell
cargo build --release -p victory
```

The produced executable is `target/release/scarlettbridge.exe`.

## Configuring and running

Copy the example configuration somewhere outside the repository or create
`victory.toml` locally:

```powershell
copy victory.example.toml victory.toml
```

Edit `[paths].game_dir` so it points at your own title files. Cache and data
paths must also remain outside the source repository. Compatibility environment
variables currently retain the `VICTORY_` prefix used by the upstream project.

Inspect the configuration:

```powershell
target\release\scarlettbridge.exe config
```

Run a title executable:

```powershell
target\release\scarlettbridge.exe run <path-to-title.exe> --console series-s --execute
```

Useful development commands:

```powershell
target\release\scarlettbridge.exe warm <title-or-archive-path>
target\release\scarlettbridge.exe precompile --used
target\release\scarlettbridge.exe translate <title-or-archive-path> --validate
```

First runs can spend substantial time translating shaders and compiling host
pipelines. That cost should fall on later runs when the cache is valid.

## Development notes

- `AGENTS.md` contains the measurement discipline and benchmark rules.
- `technical_assessment.md` explains the largest known costs and visual gaps.
- `handoff_log.md` is the engineering log, including failed experiments.
- `docs/` contains format, pipeline, memory, and compatibility notes.

A faster run with incorrect graphics is a regression, not a valid improvement.
Performance claims need matched scenes, uninstrumented runs, screenshots, and
repeatable measurements.

## Safety and asset policy

Do not commit game executables, archives, textures, audio, shader binaries,
keys, firmware, cache output, memory dumps, or other game-derived data. The
repository policy check is part of the test suite and is intentionally strict:

```powershell
cargo xtask policy
```

If a tool asks for a path inside the repository, do not bypass the refusal;
move the data outside the repository instead.

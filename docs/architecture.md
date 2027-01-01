# Architecture: cores, platforms and optional backends

CrabBoy separates emulation from everything that touches a host. This note
records the boundary rules that keep core crates platform-independent and
that tests and CI enforce (`phase-gate`: phase P1).

## Core crates (`crates/`)

Core crates compile for native and `wasm32-unknown-unknown` without GUI,
windowing, audio-device, browser-binding or graphics-API dependencies. They
must not perform file, network, host-clock or console I/O.

| Crate | Role |
|---|---|
| `emu-core` | Frontend contract: `System`, `Storage`, `Layout`, `Frame`, `AudioBuffer`, `Input`, save-state codec and the backend-agnostic `gpu` hand-off |
| `gb-core`, `gba-core` | Game Boy / GBA machines |
| `softfloat`, `arm-core`, `arm-jit`, `teak-dsp`, `pica` | 3DS arithmetic, ARM interpreters, optional native JIT, Teak DSP and the PICA200 software model |
| `ctr-crypto`, `ctr-fs`, `ctr-core`, `ctr-hle`, `gdb-stub` | 3DS engines, containers, low-level machine, high-level Horizon mode and debug protocol |
| `crab-systems` | Detection and construction of any `Box<dyn System>`; owns the feature switches |

## Platform crates (`platforms/`)

Everything host-specific lives here and is compiled per target:

| Crate | Targets | Role |
|---|---|---|
| `desktop` | Windows, Linux, macOS (x86_64, aarch64) | egui window, audio output, file dialogs |
| `cli` | native | `crab`, `ctr-diag`, `accuracy`, `phase-gate` |
| `wasm` | `wasm32-unknown-unknown` | browser bindings and demo page |
| `gpu-wgpu` | native + wasm (WebGPU) | `wgpu` implementation of `emu_core::gpu::Renderer` |

No core crate may depend on a platform crate; `crates/emu-core/tests/
architecture.rs` checks the manifests.

## Optional-backend rules

- **CPU JIT** (`arm-jit`, Cranelift): opt-in through the `jit` feature of
  `crab-systems`. The crate refuses to compile for `wasm32` with
  `compile_error!`; the interpreter in `arm-core` is the only wasm backend
  and the accuracy oracle for every JIT test. `Jit::compile_arm_alu`
  translates straight-line ARM data-processing immediate blocks (AND, EOR,
  SUB, ADD, CMP, CMN, ORR, MOV, MVN, with or without S) into Cranelift IR and
  `Jit::run` executes them on a register file and CPSR; any instruction
  outside that subset returns `None` so the caller falls back to the
  interpreter. A differential test runs 300 random ALU blocks through both
  backends and requires identical registers and CPSR. Memory, branches,
  Thumb, VFP and the rest of ARMv6K are still interpreter-only.
- **Hardware renderer** (`gpu-wgpu`): consumes the decoded command stream
  from `emu_core::gpu::GpuSource`. `WgpuRenderer::new_headless` builds the
  full wgpu device, shader module and render pipeline on the noop backend
  (enabled with the `noop` feature), so CI exercises pipeline creation and
  frame walking without a GPU; `Renderer::render` validates target spans
  through `GpuSource` and draws the placeholder ubershader triangle for
  each present. Real-backend selection and specialised PICA pipelines remain
  open. The software renderer in `pica` stays the accuracy reference.
- **Audio, storage, input, clock, networking**: frontends poll
  `System::take_audio`, supply `Storage` implementations, inject input
  through `press`/`release`/`set_axis`/`set_touch`/`set_motion` and seed the
  clock with `set_host_time`. Cores never own a device.

## Feature switches

| Feature | Where | Effect |
|---|---|---|
| `ctr` | `crab-systems` (re-exported as `ctr` in frontends) | Builds the 3DS core |
| `jit` | `crab-systems` | Adds the Cranelift ARM backend (native only) |
| `std` | `crab-systems` | Host file-system loading for desktop/CLI |
| `trace` | `ctr-core`, `gba-core` | Development tracing for diagnostics |

Release artifacts are built per target from the same sources: desktop and CLI
for Windows/Linux x86_64 and aarch64, and the wasm module for the browser.

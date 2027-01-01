# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Compat harness (phase F0): `ctr-diag --compat` prints frames rendered,
  frames/s, running state and every unhandled service command once;
  `Horizon::unhandled_commands()` exposes the report; the `ultra-sun`
  tracking suite points at the decrypted dump location under
  `roms/test-suites/3ds/`. First run of the dump: loads, runs 9 threads,
  no unhandled commands, no fatal stop, but stalls on a frame-wait loop
  after early GPU setup (see `docs/3ds/compat.md`).
- Peripheral services (phase P8): `mic:u`, `ir:u`/`ir:s` and `cam:u` in
  `ctr-hle::service::peripherals` keep and read back their settings, hand
  out never-signalled events and report no input, with tests through the
  service console.
- Hardware renderer shell (phase P7): `gpu-wgpu::WgpuRenderer::new_headless`
  creates a wgpu device and render pipeline from the placeholder ubershader
  on the noop backend, validates display/vertex spans through `GpuSource`,
  draws the placeholder triangle per present and tracks frames/presents;
  tested headlessly in CI.
- Texture pack table (phase P9): `pica::pack` hashes textures with FNV-1a
  and stores validated RGBA8 replacements by hash, with unit tests; applying
  replacements during sampling is still open.
- ARM JIT ALU blocks (phase P6): `arm-jit` gains `compile_arm_alu`/`run`,
  translating straight-line ARM data-processing immediate blocks (AND, EOR,
  SUB, ADD, CMP, CMN, ORR, MOV, MVN with optional S) into Cranelift IR with
  exact result and NZCV flag semantics; unsupported instructions return
  `None` for interpreter fallback. A differential test checks 300 random
  blocks against `arm-core`'s interpreter for identical registers and CPSR.
- Performance baseline (phase P5): `criterion` benches for the PICA shader
  interpreter and six-stage TEV combiners (`cargo bench -p pica -- --test`),
  and a `kind = "bench"` phase-gate check that runs a fixed GBA workload and
  fails below a conservative frames-per-second floor while printing the
  measured throughput.
- DSP firmware backend (phase P4): `service::dsp::TeakDsp` implements
  `DspBackend` on the Teakra port: `LoadComponent` copies the firmware into
  DSP RAM (the physical region shared with `PhysMem`), each audio frame
  steps it for half a frame of DSP cycles, its audio port samples are
  converted to `f32` and appended to the console's audio buffer, AHBM
  reaches ARM memory, and mailbox/semaphore calls go to Teak APBP. Tests
  load a small firmware image through the service and assert the samples and
  unloading behaviour; the null backend stays the default so pinned frames
  are unchanged. See `docs/3ds/hle.md`.
- High-level mode hardening (phase P3): property tests dispatch 96 arbitrary
  IPC requests per run to every table-driven service and connect arbitrary
  service names, asserting no panic and no fatal stop; `Horizon::install_service`
  lets the frontend replace a service (used by the Teak DSP backend);
  `docs/3ds/hle.md` now records service installation and the remaining limits.
- Software PICA200 fog (phase P2): `pica::fog` applies linear and LUT fog
  after the texture combiners with Z flip and the `fixed1.4.11` slope and
  offset; the command processor stores the 128-entry fog LUT written through
  `FOG_LUT_INDEX`/`FOG_LUT_DATA0..7` with an auto-advancing index. Fog is
  covered by unit and pipeline tests; the P2 gate records the P0/P1 goldens
  unchanged.
- Core/platform boundaries (phase P1): `emu_core::gpu` defines the
  backend-agnostic GPU hand-off (`GpuSource`, `Renderer`, `GpuCommand`,
  `Target`) and `System::gpu()`; the new `arm-jit` crate adds a Cranelift
  backend skeleton behind the `jit` feature (refusing to build for wasm32);
  the new `platforms/gpu-wgpu` crate adds the `wgpu`/`naga` renderer shell
  with headless WGSL validation; architecture tests enforce that cores never
  depend on platform crates. See `docs/architecture.md`.
- Testing foundation (phase P0): the `phase-gate` binary runs executable
  phase gates from `tests/gates/*.toml` and verifies golden hashes recorded in
  `tests/golden/*.sha256` and fixture checksums in
  `tests/fixtures/checksums.sha256`; golden regression tests for the ARM
  interpreter, softfloat, the PICA shader unit, the state codec and the GB/GBA
  cores; P0 save-state fixtures with old-version compatibility tests;
  property tests for container parsers, detection and the state codec; an
  `insta` snapshot of the console catalogue; `criterion` interpreter
  benchmarks; and a CI `gate` job. See `docs/testing.md`.
- Nintendo 3DS core scaffolding on the `3ds` branch, behind the
  `crab-systems/ctr` feature: `ctr-core` loads a FIRM payload into physical
  memory, keeps LCD frame time (4,481,136 ARM11 cycles) and reports both
  screens; `ctr-fs` parses FIRM images and detects NCSD, NCCH and 3DSX. See
  `docs/3ds/overview.md`.
- 3DS ARM9: `arm-core` interprets ARMv5TE (ARM and Thumb), checked by unit
  tests and by 800,000 random instructions against the ARM7TDMI of
  `gba-core`. `ctr-core` runs it behind the ARM946E-S protection unit and
  TCMs with the ARM9 interrupt controller, timers, the pad register, an event
  scheduler and display scan-out, and starts FIRM payloads the way a
  chainloader does (`docs/3ds/boot.md`). The ARM11, GPU and DSP do not exist
  yet.
- 3DS ARM11: `arm-core` adds the ARMv6K integer instruction set; `ctr-core`
  runs both cores behind the ARMv6 MMU with the MPCore interrupt controller
  and private timers, PXI, I2C and the MCU, SPI and the CODEC, PSC fills,
  VBlank interrupts and the SD/MMC controller with SD and eMMC cards. The
  boot shim stands in for the boot ROM routines homebrew calls. GodMode9
  boots to its splash screen. `ctr-fs` builds and reads FAT16 volumes, and
  `ctr-diag` runs a FIRM headlessly and reports the processors, the I/O and
  unmodelled registers.
- `softfloat`: IEEE-754 single and double precision in integer arithmetic with
  the VFP rounding modes, flush-to-zero, default NaN and cumulative flags,
  bit-exact against the host in round-to-nearest.
- `emu_core::System` gains `screens`, `frame_at`, `set_axis`, `set_touch` and
  `set_motion` with defaults that leave existing cores unchanged, `Button`
  gains `ZL` and `ZR`, and `emu_core::{mem, state}` share the heap region
  type and the save-state reader and writer.
- 3DS: fastboot3DS v1.2 and open_agb_firm run to their menus and are pinned
  beside GodMode9 (`fastboot3ds-*`, `open-agb-firm-browser`; suites can hash
  both screens). Behind them: the ARM9's DMA controller with requests from
  the SD/MMC controllers, the second SD/MMC controller and the slot routing
  of `CFG9_SDMMCCTL`, the MPCore watchdog as a timer, the GPU's transfer
  engine in the new `pica::transfer` (display transfers between the five
  framebuffer formats, texture copies), GPU fills and transfers that take
  time before they interrupt, and an SD interrupt that latches on the edge.
  `fetch_test_roms --only 3ds` unpacks `.7z` releases; `ctr-diag` gains
  `--watch=LO-HI`, the ARM9 interrupt state, fault origins and a both-screens
  hash.
- 3DS: Linux 5.11 (linux-3ds) boots on both ARM11 cores to Buildroot's login
  prompt, with the ARM9 serving virtio over PXI; pinned as `linux-login`.
  It needed: other cores' exclusive reservations cleared by any store (a
  lost spinlock release hung SMP start-up), the GIC configuration
  registers, the debug ID register on coprocessor 14, and the unused
  identification registers reading as zero. `ctr_fs::fat` builds
  directories and long file names and reads files by path; suites take
  `sd_files`; `ctr-diag` gains `--sd-dir`, `--mem`, `--save` and `--regs`.
- 3DS: the RSA engine (`ctr_crypto::RsaEngine`, hand-written Montgomery
  exponentiation, no dependencies) at 0x1000B000, and a CI comparison of
  3DS frames between the wasm module and native.
- 3DS: a high-level mode, `ctr-hle`, in which the emulator is the console's
  operating system and no console dumps are needed. So far it loads a 3DSX
  homebrew executable into a process and answers its first supervisor calls
  (`docs/3ds/hle.md`); `arm-core` hands traps to the host for it, the GPU
  register block became `ctr_core::gpu::GpuExt` to be shared by both modes,
  and `emu_core::Storage` with `crab_systems::load_media` reads large images
  in pieces. Booting Nintendo's firmware on the low-level machine is parked
  until console dumps exist.
- 3DS: `pica::shader`, an interpreter for the PICA200's shader instruction
  set with its non-IEEE float rules, and `pica::command`, the GPU's command
  lists, internal registers and shader uploads, wired to 0x10401000 with the
  P3D interrupt (`docs/3ds/gpu.md`).
- `emu_core::Layout` stacks a console's displays into one image. The desktop
  app, `crab run` and the wasm bindings draw through it, so a 3DS payload
  shows both screens; the pointer held on the bottom screen is the stylus,
  I/J/K/L move the circle pad, and C, V, Q and W are X, Y, ZL and ZR. Each
  frontend has a `ctr` feature that turns the 3DS core on. Single-display
  consoles produce the same frames and hashes as before.
- `accuracy --dump-failures DIR` writes the frame of every failing screenshot
  test in the reference encoding for diffing.
- `System::set_host_time` lets frontends seed a cartridge clock from the host;
  desktop and browser call it before loading saved RTC data. GBA now exposes
  its RTC state through `rtc_data`/`load_rtc`.
- `docs/provenance.md` records the source map for every emulated subsystem.

### Changed
- GBA HBlank status, IRQ and DMA events now fire at dot 240 instead of the
  start of the next scanline; DISPSTAT reports the VCOUNT-match flag.
- Shared implementations replace duplicated core and tooling logic: the
  save-state little-endian codec lives in `emu-core::state`, the GBA ARM and
  Thumb decoders share one condition-code evaluator, both cores trim audio
  backlog through `AudioBuffer::keep_newest`, and the desktop uses
  `DMG_PALETTE`. Save-state formats are byte-for-byte unchanged.
- `gba-diag` reuses the `crab-cli` input parser, FNV-1a hash and PNG/PPM
  encoders. Its GBA I/O and RAM tracing now needs the opt-in `gba-trace`
  feature, so the shipped `crab` and `accuracy` binaries no longer record
  trace logs.
- Documentation aligned with the current state: refreshed `README.md` status,
  known issues and design notes; `ROADMAP.md` is now the single planning
  document; `guidelines.md` adopts the reference-porting policy; updated
  `docs/releasing.md` and GBA notes.

### Removed
- Unused `emu_core` APIs: `Host`, `Error`, `Bus`, `Addressable` and `Device`
  traits, plus `Frame::to_rgb`/`set_row`/`fill`, `Button::label`,
  `Screen::pixels`, `AudioBuffer::with_capacity`, `Kind::extension`, the
  unused GBA CPU `raw_pc`/`fiq`/`fiq_masked`, and unused interrupt, exception
  vector and region-size constants.
- `docs/v1-checklist.md`; its open items now live in `ROADMAP.md`.
- GB save states are format version 5 (serial port output and the dot-timed
  PPU state added); GBA save states are format version 7 (HBlank phase,
  affine-dirty, halt request, BIOS prefetch word and boot mode added).
- Moved GB SRAM file helpers out of `gb-core`; removed the stale
  `scripts/pyboy_ref.py` helper and updated the agent guidelines and hardware
  notes to match the current workspace.

### Fixed
- GBA reset keeps battery save data and the cartridge clock; desktop and
  browser frontends flush saves before ROM switches, resets and exit, and the
  browser quick-load writes restored saves back to IndexedDB.
- GBA byte writes to IE, IF, IME, KEYCNT, DISPSTAT, timers, DMA and sound
  registers now update their live state instead of only the raw shadow byte.
- GBA `load_state` rejects mismatched memory-region lengths, invalid scanline
  phase and trailing data instead of panicking, and rolls the machine back to
  its previous state when loading fails.
- GB save-state loading rejects impossible sprite counts, timings and APU
  fields, and preserves the serial transfer byte. GB cartridge reads no longer
  panic on ROMs shorter than 16 KiB.
- GB CGB mode honours the OBJ BG-priority bit; the APU uses the correct 50%
  duty pattern and wave-channel timer period; 2 KiB SRAM cartridges are
  recognised and mirrored correctly.
- Browser audio rebuilds its output when GBC double-speed changes the sample
  rate, dropping at most one frame of audio during the switch.

### GB/GBC PPU progress (v0.4.0 in progress)

- Replaced the scanline PPU with a dot-timed mode machine: 80-dot mode 2,
  172 + fine-scroll + per-sprite fetch penalties for mode 3, 204-dot mode 0,
  the line-153/154 VBlank quirks and the 4-dot STAT/LY update delay. Mode 3
  sprite fetch pauses (6-11 dots by X position) and fine-scroll latches now
  drive the span renderer, with pixel emission delayed behind the fetcher.
- OAM is blocked in modes 2/3 and VRAM in mode 3, including the delayed STAT
  release window; LCD-enable line 0 runs mode 0 straight into mode 3.
- Initialise post-boot VRAM with the decompressed Nintendo logo, registered
  trademark tile and DMG boot tile map; corrected the CGB compatibility-mode
  boot palettes (white entry byte order) and kept DMG carts on CGB hardware in
  DMG rendering mode, with white CGB palette RAM for colour carts.
- Modelled DMG palette-write mixing (old OR new on the coincident pixel),
  the 4-dot shorter line-0 mode 2, and a pixel pipeline that trails the mode 3
  boundary into early mode 0. Added tile-fetch register sampling for LCDC
  map/tile-select, SCX and SCY, including mixed bitplanes and the CGB fetcher
  phase offset.
- Corrected MBC1/MBC1M bank switching and multicart wiring detection, MBC2
  bank-zero translation and command address decoding, CGB boot register/IO
  values, DMG-compatibility CGB IO masking, joypad select readback and the
  CGB line-144 mode-2 STAT interrupt timing. All mooneye emulator-only and
  misc tests now pass (except documented model skips), and three additional
  CGB Mealybug variants pass.
- Accuracy baseline is now **154/313** (43 improvements, 0 regressions):
  dmg-acid2 and cgb-acid2 pass, mooneye PPU acceptance is 12/12 including
  `intr_2_mode0_timing_sprites` and `lcdon_write_timing-GS`, and Mealybug
  passes BGP/OBP0 changes, SCY change, LCDC BG-map/tile-select changes and
  SCX high-bit tests on DMG and CGB. Remaining work is tracked under v0.4.0 in
  `ROADMAP.md` (window corner cases, remaining sprite/enable timing and CGB
  variants).

## [0.3.0] - 2026-09-14

Game Boy CPU timing release: the CPU is stepped per M-cycle and every
blargg CPU test, halt_bug and every mooneye acceptance test outside `ppu/`
pass. Accuracy baseline: 111 of 313.

### Added
- OAM DMA warm-up cycle, closed OAM for one cycle after the last byte, and
  bus conflicts: CPU reads on the bus the DMA engine drives return the byte
  it transferred last (mooneye `oam_dma/sources`).
- The timer's TAC glitch (disabling or re-clocking the timer while the
  selected DIV bit is set increments TIMA) and the exact TIMA/TMA write rules
  around a reload.
- Post-boot register state: DIV phase ($ABCC DMG, $2678 CGB), IF with the
  VBlank flag, TAC/P1/STAT/KEY1/VBK unused bits, the sound registers after
  the start-up chime, the LCD at the top of the frame.

### Changed
- The GB CPU ticks the bus at every memory access (M-cycle stepping);
  internal cycles of `INC rr`, `ADD HL,rr`, `LD SP,HL`, taken `JR`/`JP`/
  `CALL`/`RET`, `RET cc`, `PUSH`, `ADD SP,e` and `LD HL,SP+e` land where
  the hardware puts them. Accesses happen at the start of their M-cycle so
  an interrupt raised by the last access of an instruction is dispatched
  before the next one.
- Interrupt dispatch takes five M-cycles with a discarded opcode fetch; IE
  is sampled after the high push and IF after the low push (`PUSH` onto IE
  can cancel the dispatch to vector $0000).
- HALT with an interrupt already pending and IME set returns to HALT after
  the handler; the HALT bug fetches the byte after HALT twice.
- The serial port is clocked from DIV's bit 8 (bit 3 for the CGB's fast
  clock); an external-clock transfer waits forever without a partner.
- Unmapped I/O reads $FF; the CGB register block is hidden on the DMG.
- Save state format version 3 (OAM DMA engine state, timer reload cycle,
  serial bit counter).

### Fixed
- `cpu_instrs` no longer hangs on the DMG: the ROM detected a CGB through
  the readable KEY1 register and entered STOP for a speed switch.
- ROR by a multiple of 32 in the GBA core underflowed the carry index in
  debug builds.
- The `accuracy` runner expands `..` path segments and runs mem_timing-2 as
  a memory-result test.

## [0.2.0] - 2026-09-14

Accuracy harness release: every open-source test suite runs in CI against a
recorded baseline.

### Added
- `accuracy` runner (`platforms/cli`) driven by `tests/accuracy/suites.toml`:
  blargg (serial and memory-signature tests), mooneye and SameSuite
  (`ld b,b` register signature), dmg-acid2, cgb-acid2, mealybug and blargg
  screenshot comparisons, and the jsmolka GBA suites, run in parallel with
  per-test frame budgets. Results are compared with a committed baseline;
  CI fails on any change so improvements are recorded deliberately.
  Baseline results live in `docs/accuracy.md` (77 of 313 pass).
- gb-core: `Gb::new_with_model` boots a cartridge as DMG or CGB regardless
  of its header; `Gb::take_breakpoint` reports `ld b,b`.

### Fixed
- gb-core: the serial port now transmits the byte written to SB (blargg's
  "Passed"/"Failed" text was never visible); CGB colours expand with
  `(x << 3) | (x >> 2)` as the reference screenshots do.

### Removed
- The `probe`, `test_runner` and `run_accuracy` bins, replaced by `crab run`
  and `accuracy`.

## [0.1.2] - 2026-09-14

GBA conformance release: the jsmolka CPU, memory, BIOS and save suites
pass, Pokémon Emerald and Ruby render and sound correctly.

### Fixed
- GBA CPU: the jsmolka arm and thumb suites pass. SBC/RSC/ADC carry and
  overflow, ASR of negative values, register-specified shifts by zero,
  rotated-immediate carry, r15 as a register-shifted operand and in STR/STM
  (+12), the "P" forms of TST/TEQ/CMP/CMN, empty LDM/STM register lists,
  STM with the base in the list, and unaligned block transfers. Pokémon's
  software audio mixer produced white noise because of these.
- GBA memory: the jsmolka memory, bios and save suites pass. Byte stores to
  palette RAM / VRAM / OAM follow the hardware rules, word stores align, the
  save region is an 8-bit bus mirrored at 0x0F000000, BIOS reads from
  outside the BIOS return the last prefetched opcode, SRAM powers up as
  0xFF and flash erases by sector.
- GBA PPU: text-background palette banks came from the flip bits, sprite
  shapes had the wrong heights (rows of text drawn twice), disabled sprites
  were drawn, 256-colour sprites read their tiles from the wrong place
  (Rayquaza and Groudon were missing), mode 1 drew a BG3 and mode 2 drew
  BG0/BG1, and affine reference points only latched at VBlank. Emerald and
  Ruby now render their intros, title screens and menus correctly.
- Desktop: the FPS display counts emulated frames, not repaints.

### Added
- `gba-diag --dump-vram` also writes the I/O registers, so a dump can be
  rendered layer by layer offline.

## [0.1.1] - 2026-09-14

Polish release: project branding, a rewritten desktop audio path and
audible GBA sound.

### Added
- Project logo (`assets/`), used in the README, as the desktop window icon
  and Windows executable icon, and as the browser demo's favicon, home-screen
  icon and web manifest; `render_logo` dev tool regenerates every icon from
  the SVG in pure Rust.
- Desktop: the status bar shows how much audio is queued.
- GBA: DirectSound integration test through DMA, timers and `run_frame`.

### Fixed
- Desktop audio: playback goes through one fixed-rate ring buffer instead
  of a new rodio source per frame, so there are no gaps at frame boundaries,
  the queue is bounded to 120 ms, and loading a ROM, reset, pause,
  fast-forward and state loads clear it instead of letting the previous
  ROM's music play on. The output device is no longer reopened when the
  sample rate changes.
- Desktop pacing: a stall (file dialog, window drag, slow ROM read) no longer
  replays as a burst of frames; at most four frames catch up per update.
- Desktop: the screen texture is converted and uploaded only when a new
  frame was emulated.
- Both cores return every audio sample a frame produced instead of dropping
  the fractional sample every few frames (0.1-0.3 % deficit, audible as
  periodic clicks).
- GBA audio was silent: the bus never routed sound-register writes to the
  APU. The APU now lives on the bus; PSG registers are decoded per GBATEK
  (frequency, duty, length, envelope, noise divider and shift, wave RAM
  banks and 64-sample mode, SOUNDCNT_L/H routing and volumes, SOUNDCNT_X
  master enable, SOUNDBIAS), channels and the frame sequencer are clocked
  in CPU cycles, and mixing is integer-only in the hardware's 10-bit units.
  Save-state format is now version 6.

## [0.1.0] - 2026-09-14

First release: GB, GBC and GBA on desktop, command line and in the
browser, built for Linux and Windows on amd64 and arm64.

### Added
- `crab-systems` crate: detects the console from the ROM header (never the
  file extension) and builds any core behind `Box<dyn System>`, with an
  optional user-supplied GBA BIOS image and cold/warm boot choice.
- `emu-core`: `System::title`, `System::screen`, `System::frame_rate`, the
  `DMG_PALETTE` and `Frame::write_rgba`/`to_rgba` helpers.
- CLI: `crab info` and `crab run` headless runner for GB, GBC and GBA with
  scripted input, PNG/PPM frame dumps, WAV capture, battery saves and an
  FNV-1a-32 frame hash; `fetch_test_roms` downloads the pinned open-source
  accuracy suites (c-sp game-boy-test-roms v7.0, jsmolka gba-tests).
- wasm: system-agnostic `Emulator` binding compiled for every wasm32 build,
  and a browser demo with audio (AudioWorklet), keyboard, gamepad and touch
  input, IndexedDB battery saves and quick-save, drag-and-drop and
  `?rom=<url>` auto-load.
- Desktop: `--bios <path>` (or `gba_bios.bin` next to the ROM/executable)
  boots the GBA through a real BIOS; the console is detected from the header.
- CI on ubuntu-latest, ubuntu-24.04-arm, windows-latest and windows-11-arm
  with clippy `-D warnings`, a wasm job whose frame hashes must match native,
  a cross-architecture determinism job and a 1.88 MSRV check.
- Release workflow: Linux/Windows × amd64/arm64 archives, a web archive,
  `SHA256SUMS`, changelog-driven release notes and GitHub Pages deployment.
- GBA: EEPROM (512 B / 8 KB) save memory with size detection from the DMA
  transfer length, and save-type detection from the ROM identifier string.
- GBA: the full BIOS SWI table as high-level emulation, integer-only (resets,
  IntrWait, decompression, unfilters, BitUnPack, affine set, ArcTan,
  MidiKey2Freq, sound bias).
- GBA: S-3511A real-time clock on the cartridge GPIO port.
- GBA: save states carry timers, DMA, APU, EEPROM, RTC and GPIO state
  (format version 5).
- CLI: `gba-diag` headless runner (frame sampling, wild-PC detection, PNG
  and VRAM dumps, scripted input, tracing) and `gba-disasm`.
- Desktop: window sized for the 240x160 GBA display.

### Fixed
- Desktop: loading a file shorter than a GBA header no longer panics;
  emulation is paced at 59.7275 Hz instead of 60 Hz.
- GBA: `reset()` keeps a loaded BIOS image instead of falling back to HLE.
- GBA CPU: `bx` target alignment, Thumb decoder formats and push order, BL
  offset sign, exception-return CPSR restore, MSR field masks, ARM SWI number
  decode, user/system banked registers, LDRSH at odd addresses, memory-access
  cycle counts.
- GBA I/O and bus: IME at 0x208, IME gating of interrupts, DISPSTAT write
  mask, live byte reads, unaligned load rotation, WAITCNT timing, HALTCNT,
  VRAM mirroring (upper character and screen blocks no longer alias the
  first 32 KB).
- GBA DMA/timers: CNT_H decode, latching, repeat reload, DMA3 16-bit count,
  timer reload semantics, cascade chains, edge-triggered timer/DMA interrupts,
  HBlank DMA restricted to visible lines, FIFO refill destination check.
- GBA PPU: layer priority order, BLDCNT effect bits, second blend target and
  window effect bits.
- GBA boot: skip-BIOS register state matches the BIOS hand-off; IRQ dispatch
  and IntrWait follow the BIOS sequence with a return stub.

### Changed
- License is now AGPL-3.0-or-later (was MIT).
- Release profile uses fat LTO, one codegen unit, stripped symbols and
  `panic = "abort"`; the workspace declares `rust-version = "1.88"`.
- The wasm crate no longer has a `wasm` feature; bindings compile whenever
  the target is wasm32.

### Removed
- The Game Boy only `wav` bin (use `crab run --wav`) and the Python ROM
  fetcher (use `fetch_test_roms`).
- Workspace formatted with rustfmt; generated wasm output and a save-RAM dump
  are no longer tracked.

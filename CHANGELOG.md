# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- `emu_core::config`: shared user-settings model (volume, fast-forward
  multiplier, frame-skip threshold, scaling/fullscreen, rewind window,
  override paths, recent ROMs, keyboard and gamepad bindings) with tolerant
  `key=value` text serialization, clamping/binding repair and a stable
  per-ROM content key for per-game settings.
- Desktop settings persistence: the app loads `emu_core::config::Settings`
  from a portable `crabbox.toml` beside the executable when present, else
  `%APPDATA%\CrabBoy\config.toml` (or `~/.config/CrabBoy/config.toml`), and
  writes it back on exit.
- Desktop audio and display controls: master volume slider and mute toggle
  (menu, persisted via settings) and fullscreen toggle (View menu or F11),
  with audio gain applied before the ring buffer.
- Desktop screenshots: F12 or File -> Save Screenshot writes the current frame
  as `screenshot-NNNNNN.png` into the configured screenshot directory (or the
  current directory).
- Desktop integer-scaling option: View -> Integer scaling snaps the display
  scale to whole multiples (persisted in settings).
- Desktop frame advance: while paused, F10 or View -> Frame Advance runs
  exactly one frame and repaints.
- CLI save-state flags: `crab run --state-load PATH` restores a state before
  the run and `--state-save PATH` writes one after it.
- Desktop palette presets: added Game Boy Light (teal) and Hi-contrast
  (green) DMG palettes to the View menu.
- Desktop fast-forward speed is now configurable (1x-8x, persisted in
  settings) instead of a fixed ~4x style burst.

### Added
- Cheat-code support: `emu_core::cheat` parses Game Boy GameShark byte-write
  codes (`01VVLLHH`, low-byte-first address), `Gb` writes active cheats once
  per frame (preserved across reset), `System` gains `add_cheat`/`clear_cheats`
  hooks, and `crab run` accepts repeatable `--cheat CODE` options.

### Changed
- Dropped the Mooneye test suites from the accuracy benchmark; the tracked
  suites are now blargg, dmg-acid2/cgb-acid2, Mealybug, SameSuite and
  jsmolka.

## [1.0.0] - 2027-01-01

First feature-complete, playability-focused release: Game Boy, Game Boy
Color and Game Boy Advance on desktop, CLI and WebAssembly, with cartridge
saves, RTC, save states, HLE and real-BIOS boot, a SameBoy-derived FIFO PPU
for GB/GBC, hardware-accurate CGB HDMA/GDMA, and a playability-first CI gate
(accuracy suites are published as a known-issues report).

### Added
- `accuracy --dump-failures DIR` writes the frame of every failing screenshot
  test in the reference encoding for diffing.
- `System::set_host_time` lets frontends seed a cartridge clock from the host;
  desktop and browser call it before loading saved RTC data. GBA now exposes
  its RTC state through `rtc_data`/`load_rtc`.
- `docs/provenance.md` records the source map for every emulated subsystem.

### Changed
- CI is now playability-first: build, tests, clippy, formatting, wasm and
  frame determinism gate the build, while the accuracy suites are published
  as an informational report with an uploaded artifact. The MSRV job and the
  blocking baseline comparison were removed.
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
- GB save states are format version 6 (serial port output, the dot-timed PPU
  state and the FIFO/fetcher/window/OBJ engine state); GBA save states are
  format version 7 (HBlank phase, affine-dirty, halt request, BIOS prefetch
  word and boot mode added).
- Moved GB SRAM file helpers out of `gb-core`; removed the stale
  `scripts/pyboy_ref.py` helper and updated the agent guidelines and hardware
  notes to match the current workspace.

### Fixed
- CGB HDMA now follows hardware register semantics: HDMA1-4 writes update
  persistent source/destination pointers (with the low nibble ignored and
  $E000+ source masking), HDMA5 bit 7 reads as the paused/idle flag, a
  bit-7-clear write pauses a pending HBlank transfer and reloads its block
  count, HBlank mode copies a single block immediately when the PPU is in
  mode 0 or the LCD is off, and general-purpose transfers continue from the
  advanced pointers. SameSuite DMA now passes 4/4; accuracy baseline
  **172/313** (+4, 0 regressions).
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

- Ported SameBoy's dot-driven background/window tile fetcher, 8-entry
  background and object FIFOs and per-pixel mixing into `gb-core`'s PPU,
  replacing the span renderer. Mode 3 now ends on the calibrated STAT
  timeline while the FIFO drains the last pixels. Register-write timing,
  DMG OR-glitch, CGB hardware palette repaint, CPU CGB C fetcher behaviour
  and the one-dot DMG LCDC write delay are modelled. Mealybug coverage rises
  from 9 to 15 (DMG) and
  from 11 to 19 (CGB), with mooneye PPU timing tests, dmg-acid2/cgb-acid2
  and the baseline preserved: accuracy baseline **168/313** (14
  improvements, 0 regressions). Remaining Mealybug failures are mid-line
  LCDC enable toggles, WX-change window tests and a few CGB tile-select
  variants.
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

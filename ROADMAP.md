# Roadmap

The end goal is hardware-accurate standalone emulation of the Game Boy, Game
Boy Color and Game Boy Advance in pure Rust, released as v1.0.0 on desktop
(Windows/Linux, amd64/arm64), CLI and WebAssembly. Each milestone ships as a
GitHub release with updated accuracy results in `docs/accuracy.md`.

Scope for v1.0.0: single-system emulation of the three consoles, all standard
cartridge save types, real-BIOS and HLE boot, save states, RTC, audio and video
on every target. Link-cable multiplayer, cameras, tilt/rumble/solar/gyro
peripherals and other add-ons are out of scope unless a required accuracy suite
depends on them; unsupported hardware must be documented rather than silently
misbehaving. The GBA SP shares the AGB core (AGS-001 and AGS-101 differ only in
frontlight/panel, not in software-visible hardware), so the core targets
AGB/SP timing with no SP-specific mode.

Ported subsystem logic and its reference source are recorded in
`docs/provenance.md`.

## Current status

- Accuracy baseline: **154/313** (`docs/accuracy.md`), no regressions.
- GB CPU and timing: all configured blargg CPU/memory suites, all 66
  non-skipped mooneye acceptance tests, all 28 mooneye emulator-only tests and
  all 5 non-skipped mooneye misc tests pass.
- GB PPU: dmg-acid2, cgb-acid2 and mooneye `ppu/` 12/12 pass; Mealybug is
  9/32 DMG and 11/32 CGB. The full fetcher/FIFO/window/OBJ port is the open
  v0.4.0 item.
- GB APU/OAM bug: blargg sound 0/3, sound singles 4/32, SameSuite mostly
  failing; the integer rewrite is v0.5.0.
- GB cartridges/DMA/serial: MBC1/MBC1M/MBC2 and CGB boot I/O pass mooneye;
  SameSuite DMA 0/4 and the remaining mapper/RTC/serial work are v0.6.0.
- GBA: the jsmolka arm/thumb/memory/bios/save suites pass; scheduler, timing,
  PPU, APU, BIOS and save-hardware accuracy work is v0.7.0-v0.8.0.

## Milestones

| Release | Milestone and exit gate |
|---|---|
| v0.1.0 | Done. GBA reaches the Emerald/Ruby title screen; GB/GBC/GBA on desktop, CLI and wasm; multi-arch release pipeline and browser demo. |
| v0.1.1 | Done. Branding, desktop audio ring buffer, GBA audio wired. |
| v0.1.2 | Done. jsmolka arm/thumb/memory/bios/save suites pass; Emerald and Ruby render correctly. |
| v0.2.0 | Done. Accuracy harness (blargg, mooneye, dmg-acid2, cgb-acid2, mealybug, SameSuite, jsmolka) with a CI-enforced baseline; see `docs/accuracy.md`. |
| v0.3.0 | Done. GB M-cycle CPU: blargg cpu_instrs, instr_timing, mem_timing(-2), halt_bug pass; mooneye acceptance 100% excluding `ppu/` (111/313 overall). |
| v0.3.1 | Done (unreleased). Correctness hotfixes: GBA reset/RTC persistence, GBA byte I/O registers, save-state validation, GB CGB sprite priority, GB APU duty/wave timer, 2 KiB SRAM and ROM bounds, plus the MBC1/MBC1M/MBC2, CGB boot I/O and line-144 STAT fixes (154/313). |
| v0.4.0 | **In progress.** GB pixel-FIFO PPU: dot-based modes 2/3/0, fetcher, sprite and window FIFOs, STAT/LYC/IRQ timing. Done: dot-timed mode machine, sprite fetch penalties, boot VRAM/palettes, partial Mealybug coverage. Open: full SameBoy-style fetcher/FIFO/window/OBJ port. Gate: dmg-acid2 and cgb-acid2 pixel-exact, all Mealybug tests, mooneye `ppu/` acceptance, SameSuite PPU. |
| v0.5.0 | GB APU: integer mixer, DIV-clocked sequencer and sample clock, sweep/length/envelope/wave/noise edge cases, OAM bug. Gate: blargg dmg_sound and cgb_sound 12/12, oam_bug, SameSuite APU 100%, double-speed audio on every frontend. |
| v0.6.0 | GB/GBC cartridges and CGB details: MBC1/MBC1M, MBC2, MBC3+RTC, MBC5 and agreed additional mapper families; HDMA/GDMA timing; serial edge cases. Gate: mooneye acceptance/emulator-only/misc 100% of supported models, SameSuite DMA, rtc3test, Bully, blargg suites, zero unexplained skips. |
| v0.7.0 | GBA scheduler and memory core: sub-scanline events (HBlank at dot 240), prefetch, WS0/WS1/WS2 sequential and non-sequential wait states, open bus, DMA cycle stealing, timer/reload/cascade timing, accurate IRQ ordering. Gate: all jsmolka suites, FuzzARM and GBA memory/timing tests. |
| v0.8.0 | GBA PPU/APU/BIOS/saves: mid-scanline PPU timing, OBJ cycle budget, all modes/effects/windows/mosaic, DirectSound FIFO timing, full HLE SWIs and real-BIOS warm/cold boot, SRAM/Flash/EEPROM conformance, RTC/GPIO. Gate: jsmolka ppu/save, PPU/blend/IRQ test ROMs, real-BIOS oracle tests, commercial-ROM smoke matrix run locally. |
| v0.9.0 | Frontends and hardening: dynamic audio rates, atomic save/RTC writes, browser quick-load persistence, save-state versioning/migration, malformed ROM/state fuzzing with no panics, dead-code cleanup, docs/API sync. Gate: full test matrix, clippy/fmt, wasm and cross-architecture determinism, release dry run. |
| v1.0.0 | Release gate: every suite in `docs/accuracy.md` passes (zero fail/skip for the supported list), no known critical defects in supported scope, real-BIOS and commercial-ROM smoke checks pass, all six archives plus web build verify, provenance recorded. |

## Open work

### Subsystem gates

- [ ] **GB PPU (v0.4.0):** port the SameBoy-style dot fetcher/FIFO/window/OBJ
      state machine. Remaining Mealybug failures: window timing/WX-change
      cases, LCDC window/BG/OBJ enable and tile/map changes mid-scanline,
      OBJ-enable/size fetch timing, and CGB `*2` fetcher variants. SameSuite
      PPU currently passes only `blocking_bgpi_increase`. Gate: all Mealybug
      DMG/CGB, mooneye `ppu/` 12/12, dmg-acid2/cgb-acid2, SameSuite PPU.
- [ ] **GB APU and OAM bug (v0.5.0):** integer mixer, DIV-clocked sequencer
      and sample clock, sweep/length/envelope/wave/noise edge cases. Gate:
      blargg dmg_sound, cgb_sound and oam_bug (currently 0/3), blargg sound
      singles 32/32 (currently 4/32), SameSuite APU, double-speed audio on
      every frontend.
- [ ] **GB cartridges, CGB DMA, serial (v0.6.0):** remaining mapper families,
      HDMA/GDMA timing (SameSuite dma: `cbc_dma_cont`, `gdma_addr_mask`,
      `hdma_lcd_off`, `hdma_mode0` all fail), serial edge cases, RTC suites
      (rtc3test, Bully). Gate: mooneye acceptance/emulator-only/misc 100% of
      supported models, SameSuite DMA, rtc3test, Bully.
- [ ] **GBA scheduler/bus/CPU pipeline/DMA/timers/IRQ (v0.7.0):** sub-scanline
      events (HBlank at dot 240), prefetch buffer, WS0/WS1/WS2 sequential and
      non-sequential wait states, open bus, DMA cycle stealing, timer
      reload/cascade timing, accurate IRQ ordering. Gate: all jsmolka suites,
      FuzzARM, GBA memory/timing suites.
- [ ] **GBA PPU/APU/BIOS/saves (v0.8.0):** per-pixel mid-scanline PPU timing,
      OBJ cycle budget, all modes/effects/windows/mosaic, DirectSound FIFO
      timing, full HLE SWIs and real-BIOS warm/cold boot, SRAM/Flash/EEPROM
      conformance, RTC/GPIO. Gate: jsmolka ppu/save, PPU/blend/IRQ test ROMs,
      real-BIOS oracle tests, local commercial-ROM smoke matrix.
- [ ] **Frontends, hardening, docs (v0.9.0-v1.0.0):** see the release gate.

### Tracked gaps and deferred items

- [ ] GBA/GB save-state semantic validation should also cover cartridge
      MBC/RAM consistency once the mapper refactor lands.
- [ ] The CLI has no `--rtc` option; it deliberately keeps the deterministic
      RTC epoch for reproducible headless runs.
- [ ] Re-run the commercial-ROM frame hashes in `docs/gba/verification.md`
      (the HBlank event moved to dot 240); the ROMs are local-only.
- [ ] Real-BIOS oracle tests (`#[ignore]`d, skipped without a user BIOS) are
      not implemented yet; the real-BIOS cold path is not yet verified to
      reach the cartridge.

## Required accuracy suites

| Console | Suites |
|---|---|
| GB/GBC | blargg cpu_instrs / instr_timing / mem_timing(-2) / halt_bug, blargg dmg_sound + cgb_sound + oam_bug, mooneye acceptance + emulator-only + misc, SameSuite, dmg-acid2, cgb-acid2, Mealybug DMG/CGB, rtc3test, Bully, additional mapper tests as agreed |
| GBA | jsmolka arm/thumb/memory/bios/save/ppu, FuzzARM, PPU/blend/IRQ/memory/timing test ROMs available from community suites, real-BIOS oracle tests (local, user-supplied BIOS) |

Every suite listed in `tests/accuracy/suites.toml` must show 100% pass with no
unexplained skips before v1.0.0.

## v1.0.0 definition of done

1. `docs/accuracy.md` shows 100% pass for every suite listed in
   `tests/accuracy/suites.toml`, with no unexplained skipped tests.
2. No open severity-1 or severity-2 issues in CPU, memory, PPU, APU, timers,
   DMA, mappers, saves, RTC, BIOS, input or frontends within the stated scope.
3. `cargo test --workspace`, clippy, rustfmt, wasm build, native/wasm frame-hash
   determinism and the MSRV check all pass.
4. Save data, RTC data and save states round-trip across desktop, CLI and wasm;
   malformed ROMs and states return errors instead of panicking.
5. A representative commercial-ROM matrix (run locally with user-supplied ROMs,
   never committed) boots and plays without known visual, audio or save defects.
6. README, ROADMAP, CHANGELOG and release notes match the shipped behaviour.
7. Reference checkouts stay untracked and out of every archive; ported-subsystem
   provenance is recorded in `docs/provenance.md`; no ROMs or BIOS dumps are
   present in the repository.

## Release gate

- [ ] Accuracy suites 100% (see `docs/accuracy.md`).
- [ ] No open severity-1/2 defects in supported scope.
- [ ] `cargo test --workspace`, clippy, fmt, wasm build, determinism and MSRV
      checks pass.
- [ ] Save/RTC/state round-trips tested on desktop, CLI and wasm; malformed
      inputs return errors without panics.
- [ ] Commercial-ROM smoke matrix run locally (user-supplied ROMs, never
      committed).
- [ ] README/ROADMAP/CHANGELOG/release notes match shipped behaviour.
- [ ] Reference checkouts remain untracked and absent from the repository and
      archives; provenance recorded in `docs/provenance.md`; no ROMs or BIOS
      dumps committed.
- [ ] Release candidate built for all six archives, checksums verified, web
      demo deployed and smoke-tested.

## Nintendo 3DS (branch `3ds`)

A 3DS core is developed on the `3ds` branch and merges only when a commercial
game runs with both screens and saves on every frontend. The hardware models
(milestones M0 to M4) are done; a high-level mode that stands in for the
console's operating system (milestones H0 to H10) is in progress, and booting
Nintendo's own firmware is parked until console dumps are available. The
strategy, the milestones and the merge bar are in `docs/3ds/overview.md`. It does not change the release milestones above.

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
misbehaving. Anything deferred stays listed in `docs/v1-checklist.md`.

| Release | Milestone and exit gate |
|---|---|
| v0.1.0 | Done. GBA reaches the Emerald/Ruby title screen; GB/GBC/GBA on desktop, CLI and wasm; multi-arch release pipeline and browser demo. |
| v0.1.1 | Done. Branding, desktop audio ring buffer, GBA audio wired. |
| v0.1.2 | Done. jsmolka arm/thumb/memory/bios/save suites pass; Emerald and Ruby render correctly. |
| v0.2.0 | Done. Accuracy harness (blargg, mooneye, dmg-acid2, cgb-acid2, mealybug, SameSuite, jsmolka) with a CI-enforced baseline; see `docs/accuracy.md`. |
| v0.3.0 | Done. GB M-cycle CPU: blargg cpu_instrs, instr_timing, mem_timing(-2), halt_bug pass; mooneye acceptance 100% excluding `ppu/` (111/313 overall). |
| v0.3.1 | Correctness hotfixes: GBA reset/RTC persistence, GBA byte I/O registers, save-state validation, GB CGB sprite priority, GB APU duty/wave timer, 2 KiB SRAM and ROM bounds. Gate: regression tests for each, workspace green. |
| v0.4.0 | GB pixel-FIFO PPU: dot-based modes 2/3/0, fetcher, sprite and window FIFOs, STAT/LYC/IRQ timing. Gate: dmg-acid2 and cgb-acid2 pixel-exact, all Mealybug tests, mooneye `ppu/` acceptance, SameSuite PPU. |
| v0.5.0 | GB APU: integer mixer, DIV-clocked sequencer and sample clock, sweep/length/envelope/wave/noise edge cases, OAM bug. Gate: blargg dmg_sound and cgb_sound 12/12, oam_bug, SameSuite APU 100%, double-speed audio on every frontend. |
| v0.6.0 | GB/GBC cartridges and CGB details: MBC1/MBC1M, MBC2, MBC3+RTC, MBC5 and agreed additional mapper families; HDMA/GDMA timing; serial edge cases. Gate: mooneye acceptance/emulator-only/misc 100%, SameSuite DMA, rtc3test, Bully, blargg suites, zero unexplained skips. |
| v0.7.0 | GBA scheduler and memory core: sub-scanline events (HBlank at dot 240), prefetch, WS0/WS1/WS2 sequential and non-sequential wait states, open bus, DMA cycle stealing, timer/reload/cascade timing, accurate IRQ ordering. Gate: all jsmolka suites, FuzzARM and GBA memory/timing tests. |
| v0.8.0 | GBA PPU/APU/BIOS/saves: mid-scanline PPU timing, OBJ cycle budget, all modes/effects/windows/mosaic, DirectSound FIFO timing, full HLE SWIs and real-BIOS warm/cold boot, SRAM/Flash/EEPROM conformance, RTC/GPIO. Gate: jsmolka ppu/save, PPU/blend/IRQ test ROMs, real-BIOS oracle tests, commercial-ROM smoke matrix run locally. |
| v0.9.0 | Frontends and hardening: dynamic audio rates, atomic save/RTC writes, browser quick-load persistence, save-state versioning/migration, malformed ROM/state fuzzing with no panics, dead-code cleanup, docs/API sync. Gate: full test matrix, clippy/fmt, wasm and cross-architecture determinism, release dry run. |
| v1.0.0 | Release gate: every suite in `docs/accuracy.md` passes (zero fail/skip for the supported list), no known critical defects in supported scope, real-BIOS and commercial-ROM smoke checks pass, all six archives plus web build verify, reference checkout removed. |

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
7. `mgba-master/` is gitignored, untracked and deleted before the release tag;
   no reference-emulator code or ROMs are present in the repository.

## Nintendo 3DS (branch `3ds`)

A 3DS core is developed on the `3ds` branch and merges only when a commercial
game runs with both screens and saves on every frontend. The hardware models
(milestones M0 to M4) are done; a high-level mode that stands in for the
console's operating system (milestones H0 to H10) is in progress, and booting
Nintendo's own firmware is parked until console dumps are available. The
strategy, the milestones and the merge bar are in `docs/3ds/overview.md`. It does not change the release milestones above.

# v1.0.0 checklist

Tracks the path from v0.3.0 to the v1.0.0 release gate. `ROADMAP.md` defines
the milestones; this file records the concrete supported surface and open
items.

## Scope

- Consoles: Game Boy (DMG), Game Boy Color (CGB, including DMG compatibility
  mode), Game Boy Advance.
- Targets: desktop (Windows/Linux, amd64/arm64), `crab` CLI, WebAssembly/browser.
- Required behaviour: CPU, memory, PPU, APU, timers, DMA/HDMA, interrupts,
  input, cartridge mappers and save hardware, RTC, save states, HLE BIOS and
  real-BIOS cold/warm boot, deterministic integer emulation.
- Out of scope for v1.0.0 unless a required suite depends on it: link-cable
  multiplayer, Game Boy camera/printer, tilt/rumble/solar/gyro and other
  add-ons. These must be documented as unsupported.
- Reference checkout `mgba-master/` is local-only, gitignored, never committed
  and deleted before tagging v1.0.0.

## Phase 1 progress (v0.3.1 hotfixes)

- [x] GBA reset preserves battery save and RTC state.
- [x] Desktop/wasm flush saves before ROM switch and reset; CLI writes its
      `--sav` on completion as before.
- [x] GBA RTC exposed through `System` (`rtc_data`/`load_rtc`) and seeded from
      the host clock by desktop and browser frontends.
- [x] GBA 8-bit writes reach special I/O registers (IE, IF, IME, KEYCNT,
      DISPSTAT, timers, DMA, sound).
- [x] GBA `DISPSTAT` HBlank flag is no longer permanently asserted.
- [x] GBA save-state loader rejects malformed lengths instead of panicking.
- [x] GB save states validate ROM size, sprite count and other indices; missing
      fields (`serial_out`, GBA `affine_dirty`, `bios_last`, `halt_requested`)
      are serialized.
- [x] GB CGB mode honours the OBJ BG-priority bit.
- [x] GB APU 50% duty pattern and wave timer period corrected.
- [x] GB 2 KiB SRAM and short-ROM bounds handled.
- [x] `gb-core` performs no file I/O or console printing.
- [x] Browser quick-load persists restored saves and handles audio-rate changes.

Also completed in this pass:

- [x] GBA save-state load rolls back to the previous machine state on any
      validation or trailing-data error; scanline and HBlank phase are
      validated.

Still open from the original findings (next pass):

- [ ] GBA/GB save-state semantic validation should also cover cartridge
      MBC/RAM consistency once the mapper refactor lands.
- [ ] CLI has no `--rtc` option; it deliberately keeps the deterministic RTC
      epoch for reproducible headless runs.
- [ ] Re-run the commercial-ROM frame hashes in `docs/gba/verification.md`
      (the HBlank event moved to dot 240); ROMs are local-only.

## Phase 2 progress (v0.4.0 GB/GBC PPU)

Done so far:

- [x] Dot-timed mode machine (modes 0-3), line-153/154 quirks, 4-dot STAT/LY
      update delay, LCD-enable first-line sequence, OAM/VRAM access locking.
- [x] Sprite fetch penalties (6-11 dots by X position) folded into mode 3 and
      pixel emission timing; SCX fine-scroll latch behaviour.
- [x] Post-boot VRAM logo/trademark/DMG map initialisation; CGB compatibility
      boot palettes and DMG-cart-on-CGB rendering mode.
- [x] dmg-acid2 and cgb-acid2 pass; mooneye PPU acceptance 12/12 (including
      `intr_2_mode0_timing_sprites` and `lcdon_write_timing-GS`).
- [x] Mid-scanline palette writes, line-0 short mode 2, and tile-fetch
      sampling for LCDC map/tile-select, SCX and SCY: Mealybug passes
      BGP/OBP0 changes, SCY change, BG-map and tile-select changes and SCX
      high-bit tests on DMG and CGB; m2_win_en_toggle and m3_scx_low_3_bits
      pass on both models.
- [x] MBC1/MBC1M, MBC2, CGB boot IO/registers and line-144 STAT timing:
      mooneye emulator-only 28/28 and mooneye misc 5/5 non-skipped pass;
      accuracy baseline 154/313.

Still open:

- [ ] Full Mealybug window/fetcher pipeline: window WX/WY races, enable/
      re-enable quirks, window map/tile-select mixing and OBJ enable/size
      fetch-time timing.
- [ ] Same-suite PPU and the remaining v0.4.0 gate items before tagging.
- [ ] v0.5.0+ (APU, remaining cartridges, GBA scheduler/PPU/APU/BIOS).

## Accuracy suites required for v1.0.0

| Console | Suites |
|---|---|
| GB/GBC | blargg cpu_instrs / instr_timing / mem_timing(-2) / halt_bug, blargg dmg_sound + cgb_sound + oam_bug, mooneye acceptance + emulator-only + misc, SameSuite, dmg-acid2, cgb-acid2, Mealybug DMG/CGB, rtc3test, Bully, additional mapper tests as agreed |
| GBA | jsmolka arm/thumb/memory/bios/save/ppu, FuzzARM, PPU/blend/IRQ/memory/timing test ROMs available from community suites, real-BIOS oracle tests (local, user-supplied BIOS) |

Every suite listed in `tests/accuracy/suites.toml` must show 100% pass with no
unexplained skips before v1.0.0.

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
- [ ] `mgba-master/` deleted and absent from the repository and archives.
- [ ] Release candidate built for all six archives, checksums verified, web
      demo deployed and smoke-tested.

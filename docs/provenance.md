# Provenance of emulation logic

CrabBoy follows the policy in [`guidelines.md`](../guidelines.md): subsystem
logic may be copied, ported, translated or adapted from whichever reference
emulator has the best implementation for the job, and reference-project
licensing is not a constraint on this project. This file records what each
subsystem currently derives from, so provenance is never lost.

Reference checkouts and archives are kept untracked under the gitignored
`target/ref/` directory (and the legacy `/mgba-master/` checkout). They are
never committed, never packaged in release archives, and ROMs/BIOS dumps are
never committed.

## Source map

| Subsystem | Current source | Planned / next reference |
|---|---|---|
| GB CPU and memory timing | Original implementation validated against blargg and mooneye | — |
| GB PPU | Dot-timed mode machine (original) plus a port of SameBoy's `Core/display.c` tile fetcher, background/object FIFOs, per-pixel mixing, window/object state machine and CGB-C register timing; validated against dmg-acid2, cgb-acid2, mooneye `ppu/` and Mealybug (15/32 DMG, 19/32 CGB) | Gambatte and mGBA as cross-checks for the remaining Mealybug window/LCDC enable cases |
| GB APU and OAM bug | Original integer-timer channels with a floating-point mixer; unit tests only | SameBoy, Gambatte and mGBA channel state machines and timing in the v0.5.0 integer rewrite |
| GB cartridges, RTC, serial, DMA/HDMA | Original implementations; MBC1/MBC1M/MBC2 validated against mooneye emulator-only | mGBA and SameBoy for remaining mapper, RTC, serial and HDMA edge cases |
| GBA CPU (ARM/Thumb decoder, exceptions) | Original implementation validated against jsmolka arm/thumb/memory/bios/save | NanoBoyAdvance as primary reference for pipeline and prefetch behaviour |
| GBA scheduler, bus, DMA, timers, IRQ | Original simplified model (fixed wait states, no prefetch, DMA does not stall the CPU) | NanoBoyAdvance primary (event scheduler, cycle-accurate bus/prefetch/DMA/timers/IRQ); SkyEmu cross-check; mGBA compatibility edge cases; GBATEK specs |
| GBA PPU | Original scanline renderer | NanoBoyAdvance per-pixel PPU (mid-scanline timing, OBJ cycle budget, latches); SkyEmu cross-check |
| GBA APU, BIOS HLE, saves, RTC | Original implementations; jsmolka save tests and unit tests | NanoBoyAdvance and SkyEmu references for DirectSound FIFO timing, PSG quirks, SWIs and save hardware |
| Frontends, accuracy harness, save-state codec | Original implementations | — |

## Recording a port

When a subsystem (or a substantial part of one) is ported or adapted from a
reference, add an entry to this file in the same commit:

- the subsystem and files touched;
- the reference project, version/commit and source files;
- whether the code was copied, translated or reimplemented from the reference;
- the suites and frame hashes that verify the port.

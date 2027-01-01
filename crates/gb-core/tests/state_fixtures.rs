//! Golden and save-state compatibility tests for the Game Boy core.
//!
//! The fixture under `tests/fixtures/state/` was recorded by phase P0. It must
//! keep loading and must keep producing the same machine state; a change to
//! the state format needs a migration plus a new fixture, not an edit to the
//! old one.

use emu_core::System;
use gb_core::{Cartridge, Gb};
use std::io::Read;

fn fnv1a(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// A 32 KiB cartridge whose program at 0x100 counts in A and writes the
/// counter to 0xC000 forever.
fn golden_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let program = [
        0x3E, 0x01, // ld a, 1
        0x3C, // inc a
        0xEA, 0x00, 0xC0, // ld (0xC000), a
        0x18, 0xFA, // jr 0x102
    ];
    rom[0x100..0x100 + program.len()].copy_from_slice(&program);
    rom
}

fn fixture() -> Vec<u8> {
    let gz = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/state/gb_golden.state.gz"
    ));
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&gz[..])
        .read_to_end(&mut out)
        .expect("fixture is valid gzip");
    out
}

fn state_hash(emu: &Gb) -> u64 {
    fnv1a(&[&emu.save_state(), emu.framebuffer()])
}

const GOLDEN_HASH: u64 = 12_826_896_119_234_722_186;

#[test]
fn golden_gb_frame_hash_from_boot() {
    let mut emu = Gb::new(Cartridge::load(&golden_rom()).unwrap());
    for _ in 0..60 {
        emu.run_frame();
    }
    assert_eq!(state_hash(&emu), GOLDEN_HASH, "golden gb state hash");
}

#[test]
fn p0_gb_state_fixture_resumes_identically() {
    let mut emu = Gb::new(Cartridge::load(&golden_rom()).unwrap());
    emu.load_state(&fixture()).expect("P0 gb fixture must load");
    for _ in 0..50 {
        emu.run_frame();
    }
    assert_eq!(
        state_hash(&emu),
        GOLDEN_HASH,
        "fixture (10 frames) + 50 frames must match a 60-frame boot"
    );
}

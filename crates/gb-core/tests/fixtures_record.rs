//! Fixture recorder. Ignored by default; run explicitly after a deliberate
//! state-format change and review the recorded bytes and hash.

use emu_core::System;
use flate2::write::GzEncoder;
use flate2::Compression;
use gb_core::{Cartridge, Gb};
use std::io::Write;

fn golden_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let program = [0x3E, 0x01, 0x3C, 0xEA, 0x00, 0xC0, 0x18, 0xFA];
    rom[0x100..0x100 + program.len()].copy_from_slice(&program);
    rom
}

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

#[test]
#[ignore = "writes tests/fixtures/state/gb_golden.state.gz"]
fn record_gb_fixture() {
    let mut emu = Gb::new(Cartridge::load(&golden_rom()).unwrap());
    for _ in 0..10 {
        emu.run_frame();
    }
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&emu.save_state()).unwrap();
    let gz = enc.finish().unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/state");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gb_golden.state.gz"), gz).unwrap();

    let mut boot = Gb::new(Cartridge::load(&golden_rom()).unwrap());
    for _ in 0..60 {
        boot.run_frame();
    }
    println!(
        "GB_HASH={}",
        fnv1a(&[&boot.save_state(), boot.framebuffer()])
    );
}

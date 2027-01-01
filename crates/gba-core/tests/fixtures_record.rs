//! Fixture recorder. Ignored by default; run explicitly after a deliberate
//! state-format change and review the recorded bytes and hash.

use emu_core::{System, DMG_PALETTE};
use flate2::write::GzEncoder;
use flate2::Compression;
use gba_core::Gba;
use std::io::Write;

fn golden_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x4000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes()); // b .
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
#[ignore = "writes tests/fixtures/state/gba_golden.state.gz"]
fn record_gba_fixture() {
    let mut boot = Gba::new(golden_rom());
    for _ in 0..30 {
        boot.run_frame();
    }
    println!(
        "GBA_HASH={}",
        fnv1a(&[&boot.save_state(), &boot.frame_at(0).to_rgba(&DMG_PALETTE)])
    );

    let mut emu = Gba::new(golden_rom());
    for _ in 0..10 {
        emu.run_frame();
    }
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&emu.save_state()).unwrap();
    let gz = enc.finish().unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/state");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gba_golden.state.gz"), gz).unwrap();
}

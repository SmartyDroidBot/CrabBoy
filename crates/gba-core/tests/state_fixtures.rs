//! Golden and save-state compatibility tests for the GBA core.

use emu_core::{System, DMG_PALETTE};
use gba_core::Gba;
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

fn golden_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x4000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes()); // b .
    rom
}

fn fixture() -> Vec<u8> {
    let gz = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/state/gba_golden.state.gz"
    ));
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&gz[..])
        .read_to_end(&mut out)
        .expect("fixture is valid gzip");
    out
}

fn state_hash(gba: &Gba) -> u64 {
    fnv1a(&[&gba.save_state(), &gba.frame_at(0).to_rgba(&DMG_PALETTE)])
}

const GOLDEN_HASH: u64 = 11_200_077_495_227_726_965;

#[test]
fn golden_gba_frame_hash_from_boot() {
    let mut gba = Gba::new(golden_rom());
    for _ in 0..30 {
        gba.run_frame();
    }
    assert_eq!(state_hash(&gba), GOLDEN_HASH, "golden gba state hash");
}

#[test]
fn p0_gba_state_fixture_resumes_identically() {
    let mut gba = Gba::new(golden_rom());
    gba.load_state(&fixture())
        .expect("P0 gba fixture must load");
    for _ in 0..20 {
        gba.run_frame();
    }
    assert_eq!(
        state_hash(&gba),
        GOLDEN_HASH,
        "fixture (10 frames) + 20 frames must match a 30-frame boot"
    );
}

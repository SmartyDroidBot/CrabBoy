//! Full-machine save states for the GBA.
//!
//! A state is `b"CRGA"` (4-byte magic) + a little-endian u32 version, followed
//! by the serialized CPU, I/O, main memory, save cartridge and frame-timing
//! state. All lengths are little-endian u32-prefixed so a reader can bounds-check
//! every field; loading validates the magic, version and each length.

use crate::cpu::CpuSave;
use crate::gba::Gba;
use crate::io::IoSave;
use crate::save::SaveType;
use emu_core::state::{Reader, Writer};

/// Magic header identifying a CrabBoy GBA save state.
pub const STATE_MAGIC: &[u8; 4] = b"CRGA";
/// Current save-state format version.
pub const STATE_VERSION: u32 = 7;

fn save_type_to_u8(t: SaveType) -> u8 {
    match t {
        SaveType::None => 0,
        SaveType::Sram => 1,
        SaveType::Flash => 2,
        SaveType::Eeprom => 3,
    }
}

fn save_type_from_u8(v: u8) -> Result<SaveType, String> {
    Ok(match v {
        0 => SaveType::None,
        1 => SaveType::Sram,
        2 => SaveType::Flash,
        3 => SaveType::Eeprom,
        _ => return Err(format!("unknown save type {v}")),
    })
}

fn copy_exact(dst: &mut [u8], src: &[u8], name: &str) -> Result<(), String> {
    if dst.len() != src.len() {
        return Err(format!(
            "save state {name} has wrong size ({} bytes, expected {})",
            src.len(),
            dst.len()
        ));
    }
    dst.copy_from_slice(src);
    Ok(())
}

fn save_cpu(w: &mut Writer, gba: &Gba) {
    let s = gba.cpu.save();
    for r in s.regs {
        w.u32(r);
    }
    w.u32(s.pc);
    w.u32(s.cpsr);
    for v in s.base_r8_12 {
        w.u32(v);
    }
    for v in s.fiq_r8_12 {
        w.u32(v);
    }
    for v in s.sp {
        w.u32(v);
    }
    for v in s.lr {
        w.u32(v);
    }
    for v in s.spsr {
        w.u32(v);
    }
    w.u32(s.cycles);
    w.u8(s.halted as u8);
    w.u16(s.bios_wait.unwrap_or(0));
    w.u32(s.bios_wait_pc);
}

fn load_cpu(r: &mut Reader, gba: &mut Gba) -> Result<(), String> {
    let mut s = CpuSave {
        regs: [0; 16],
        pc: 0,
        cpsr: 0,
        base_r8_12: [0; 5],
        fiq_r8_12: [0; 5],
        sp: [0; 6],
        lr: [0; 6],
        spsr: [0; 6],
        cycles: 0,
        halted: false,
        bios_wait: None,
        bios_wait_pc: 0,
    };
    for x in s.regs.iter_mut() {
        *x = r.u32()?;
    }
    s.pc = r.u32()?;
    s.cpsr = r.u32()?;
    for x in s.base_r8_12.iter_mut() {
        *x = r.u32()?;
    }
    for x in s.fiq_r8_12.iter_mut() {
        *x = r.u32()?;
    }
    for x in s.sp.iter_mut() {
        *x = r.u32()?;
    }
    for x in s.lr.iter_mut() {
        *x = r.u32()?;
    }
    for x in s.spsr.iter_mut() {
        *x = r.u32()?;
    }
    s.cycles = r.u32()?;
    s.halted = r.u8()? != 0;
    s.bios_wait = match r.u16()? {
        0 => None,
        mask => Some(mask),
    };
    s.bios_wait_pc = r.u32()?;
    gba.cpu.restore(s);
    // BIOS presence is a static property of the bus, not of the saved CPU.
    gba.cpu.set_has_bios(gba.bus.has_real_bios());
    Ok(())
}

/// Serialize the whole machine.
pub fn save_state(gba: &Gba) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(STATE_MAGIC);
    w.u32(STATE_VERSION);

    save_cpu(&mut w, gba);

    // I/O.
    let io = gba.bus.io.snapshot();
    w.bytes(&io.regs);
    w.u16(io.keypad);
    w.u16(io.keycnt);
    w.u16(io.ie);
    w.u16(io.iflags);
    w.u8(io.ime as u8);
    w.u16(io.vcount);
    w.bool(io.affine_dirty);
    w.bool(io.halt_requested);

    // Main memory.
    w.bytes(gba.bus.ewram.as_ref());
    w.bytes(gba.bus.iwram.as_ref());
    w.bytes(gba.bus.vram.as_ref());
    w.bytes(gba.bus.palram.as_ref());
    w.bytes(gba.bus.oam.as_ref());

    // Save cartridge.
    w.u8(save_type_to_u8(gba.bus.save.kind()));
    w.u8(gba.bus.save.flash_bank() as u8);
    w.bytes(gba.bus.save.raw());

    // Frame timing.
    w.u32(gba.line_cycles);
    w.u32(gba.line);
    w.bool(gba.line_hblank);
    w.u64(gba.frame_count);
    w.bool(gba.cold);

    // Peripherals (format version 5).
    gba.bus.timers.save(&mut w);
    gba.bus.dma.save(&mut w);
    gba.bus.apu.save(&mut w);
    w.raw(&gba.bus.save.eeprom.save_state_sm());
    w.raw(&gba.bus.rtc.save_state());
    w.u8(gba.bus.gpio_data);
    w.u8(gba.bus.gpio_dir);
    w.bool(gba.bus.gpio_readable);
    w.u32(gba.bus.open_bus);
    w.u32(gba.bus.bios_last);
    w.u32(gba.ppu.bg2_ref_x as u32);
    w.u32(gba.ppu.bg2_ref_y as u32);
    w.u32(gba.ppu.bg3_ref_x as u32);
    w.u32(gba.ppu.bg3_ref_y as u32);
    w.u32(gba.last_unknown_swi.unwrap_or(u32::MAX));

    w.into_bytes()
}

/// Restore a machine from a serialized state. On any error the previous
/// machine state is restored before the error is returned.
pub fn load_state(gba: &mut Gba, data: &[u8]) -> Result<(), String> {
    let backup = save_state(gba);
    match load_state_inner(gba, data) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = load_state_inner(gba, &backup);
            Err(e)
        }
    }
}

fn load_state_inner(gba: &mut Gba, data: &[u8]) -> Result<(), String> {
    let mut r = Reader::new(data);
    let magic = r.take(4).map_err(|_| "state too short".to_string())?;
    if magic != STATE_MAGIC.as_slice() {
        return Err(format!("bad magic: {magic:?}"));
    }
    let version = r.u32()?;
    if version != STATE_VERSION {
        return Err(format!("unsupported version {version}"));
    }

    load_cpu(&mut r, gba)?;

    let regs = r.bytes()?;
    let keypad = r.u16()?;
    let keycnt = r.u16()?;
    let ie = r.u16()?;
    let iflags = r.u16()?;
    let ime = r.u8()? != 0;
    let vcount = r.u16()?;
    let affine_dirty = r.bool()?;
    let halt_requested = r.bool()?;
    gba.bus.io.restore(IoSave {
        regs: regs.try_into().map_err(|_| "IO regs wrong size")?,
        keypad,
        keycnt,
        ie,
        iflags,
        ime,
        vcount,
        affine_dirty,
        halt_requested,
    });

    let ewram = r.bytes()?;
    let iwram = r.bytes()?;
    let vram = r.bytes()?;
    let palram = r.bytes()?;
    let oam = r.bytes()?;
    copy_exact(gba.bus.ewram.as_mut_slice(), &ewram, "EWRAM")?;
    copy_exact(gba.bus.iwram.as_mut_slice(), &iwram, "IWRAM")?;
    copy_exact(gba.bus.vram.as_mut_slice(), &vram, "VRAM")?;
    copy_exact(gba.bus.palram.as_mut_slice(), &palram, "PALRAM")?;
    copy_exact(gba.bus.oam.as_mut_slice(), &oam, "OAM")?;

    let save_type = save_type_from_u8(r.u8()?)?;
    let bank = r.u8()? as usize;
    let save_data = r.bytes()?;
    gba.bus.save.set_kind(save_type);
    gba.bus.save.set_flash_bank(bank);
    gba.bus.save.load(&save_data);

    gba.line_cycles = r.u32()?;
    gba.line = r.u32()?;
    gba.line_hblank = r.bool()?;
    gba.frame_count = r.u64()?;
    gba.cold = r.bool()?;
    if gba.line >= crate::ppu::LINES_PER_FRAME {
        return Err(format!("save state has invalid scanline {}", gba.line));
    }
    if gba.line_cycles >= crate::ppu::CYCLES_PER_LINE {
        return Err(format!(
            "save state has invalid line cycle {}",
            gba.line_cycles
        ));
    }
    let in_hblank = gba.line_cycles >= crate::ppu::VISIBLE_DOTS * 4;
    if gba.line_hblank != in_hblank {
        return Err("save state has inconsistent HBlank phase".to_string());
    }

    gba.bus.timers.load(&mut r)?;
    gba.bus.dma.load(&mut r)?;
    gba.bus.apu.load(&mut r)?;
    gba.bus.save.eeprom.load_state_sm(&r.array()?);
    gba.bus.rtc.load_state(&r.array()?);
    gba.bus.gpio_data = r.u8()? & 0x0F;
    gba.bus.gpio_dir = r.u8()? & 0x0F;
    gba.bus.gpio_readable = r.bool()?;
    gba.bus.open_bus = r.u32()?;
    gba.bus.bios_last = r.u32()?;
    gba.ppu.bg2_ref_x = r.u32()? as i32;
    gba.ppu.bg2_ref_y = r.u32()? as i32;
    gba.ppu.bg3_ref_x = r.u32()? as i32;
    gba.ppu.bg3_ref_y = r.u32()? as i32;
    gba.last_unknown_swi = match r.u32()? {
        u32::MAX => None,
        n => Some(n),
    };

    r.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::gba::Gba;
    use emu_core::System;

    #[test]
    fn malformed_memory_length_returns_an_error_instead_of_panicking() {
        let mut gba = Gba::new(vec![0; 0x4000]);
        let mut data = gba.save_state();
        // header (8) + CPU save (195) + IO save (1028 + 13) lands on the
        // EWRAM length prefix.
        let ewram_len = 8 + 195 + 1028 + 13;
        assert_eq!(
            u32::from_le_bytes(data[ewram_len..ewram_len + 4].try_into().unwrap()),
            0x4_0000
        );
        data[ewram_len..ewram_len + 4].copy_from_slice(&0u32.to_le_bytes());
        let err = gba.load_state(&data).unwrap_err();
        assert!(err.contains("EWRAM"), "{err}");
    }

    #[test]
    fn transient_io_and_line_state_survive_a_round_trip() {
        let mut gba = Gba::new(vec![0; 0x4000]);
        gba.line_cycles = 960;
        gba.line_hblank = true;
        gba.bus.io.affine_dirty = true;
        gba.bus.io.halt_requested = true;
        gba.bus.bios_last = 0x1234_5678;
        gba.cold = true;
        let saved = gba.save_state();

        let mut copy = Gba::new(vec![0; 0x4000]);
        copy.load_state(&saved).unwrap();
        assert!(copy.bus.io.affine_dirty);
        assert!(copy.bus.io.halt_requested);
        assert_eq!(copy.bus.bios_last, 0x1234_5678);
        assert!(copy.line_hblank);
        assert!(copy.cold);
        assert_eq!(copy.save_state(), saved);
    }

    #[test]
    fn failed_load_leaves_the_machine_untouched() {
        let mut gba = Gba::new(vec![0; 0x4000]);
        gba.bus.write32(0x0300_0000, 0xDEAD_BEEF);
        for _ in 0..2 {
            gba.run_frame();
        }
        gba.bus.write32(0x0300_0004, 0x1234_5678);
        let before = gba.save_state();

        // A structurally complete state with a bad trailing byte is rejected
        // only after every field has been read into the machine.
        let mut bad = before.clone();
        bad.push(0xAA);
        assert!(gba.load_state(&bad).is_err());
        assert_eq!(gba.save_state(), before, "failed load must roll back");

        // An unknown version is rejected before any mutation.
        let mut bad = before.clone();
        bad[4..8].copy_from_slice(&99u32.to_le_bytes());
        assert!(gba.load_state(&bad).is_err());
        assert_eq!(gba.save_state(), before);
    }
}

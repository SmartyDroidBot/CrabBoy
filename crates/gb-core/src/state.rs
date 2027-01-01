//! Full-machine save states in a binary format.
//!
//! A state is `b"CBSV"` (4-byte magic) + a little-endian u32 version, followed
//! by the serialized [`Cpu`] and then the [`Bus`]. Fields use the shared
//! little-endian codec in [`emu_core::state`]; loading validates the magic,
//! version and every field, and never panics on malformed input.

use crate::bus::Bus;
use crate::cartridge::{Cartridge, MbcType};
use crate::cpu::Cpu;
use crate::devices::apu::{Apu, Envelope, Noise, Square, Wave};
use crate::devices::joypad::Joypad;
use crate::devices::ppu::{EnginePhase, Fifo, FifoItem, Ppu};
use crate::devices::timer::Timer;
use emu_core::audio::AudioBuffer;
use emu_core::state::{Reader, Writer};

/// Magic header identifying a CrabBoy save state.
pub const STATE_MAGIC: &[u8; 4] = b"CBSV";
/// Current save-state format version.
pub const STATE_VERSION: u32 = 6;

/// Encode a cartridge's MBC type as a single byte.
fn mbc_to_u8(mbc: MbcType) -> u8 {
    match mbc {
        MbcType::RomOnly => 0,
        MbcType::Mbc1 => 1,
        MbcType::Mbc2 => 2,
        MbcType::Mbc3 => 3,
        MbcType::Mbc5 => 4,
        MbcType::Other => 5,
    }
}

fn mbc_from_u8(v: u8) -> Result<MbcType, String> {
    Ok(match v {
        0 => MbcType::RomOnly,
        1 => MbcType::Mbc1,
        2 => MbcType::Mbc2,
        3 => MbcType::Mbc3,
        4 => MbcType::Mbc5,
        5 => MbcType::Other,
        _ => return Err(format!("unknown MBC discriminator {v}")),
    })
}

fn save_cpu(w: &mut Writer, cpu: &Cpu) {
    w.u8(cpu.a);
    w.u8(cpu.f);
    w.u8(cpu.b);
    w.u8(cpu.c);
    w.u8(cpu.d);
    w.u8(cpu.e);
    w.u8(cpu.h);
    w.u8(cpu.l);
    w.u16(cpu.sp);
    w.u16(cpu.pc);
    w.bool(cpu.ime);
    w.bool(cpu.ei_pending);
    w.bool(cpu.halted);
    w.bool(cpu.stopped);
    w.bool(cpu.halt_bug);
    w.u64(cpu.timer_interrupts);
}

fn load_cpu(r: &mut Reader) -> Result<Cpu, String> {
    Ok(Cpu {
        a: r.u8()?,
        f: r.u8()?,
        b: r.u8()?,
        c: r.u8()?,
        d: r.u8()?,
        e: r.u8()?,
        h: r.u8()?,
        l: r.u8()?,
        sp: r.u16()?,
        pc: r.u16()?,
        ime: r.bool()?,
        ei_pending: r.bool()?,
        halted: r.bool()?,
        stopped: r.bool()?,
        halt_bug: r.bool()?,
        breakpoint: false,
        ticked: 0,
        timer_interrupts: r.u64()?,
    })
}

fn save_cartridge(w: &mut Writer, c: &Cartridge) {
    w.str(&c.title);
    w.u8(mbc_to_u8(c.mbc));
    w.u8(c.cgb_flag);
    w.bytes(&c.rom);
    w.bytes(&c.ram);
    w.u32(c.num_rom_banks as u32);
    w.u32(c.num_ram_banks as u32);
    w.u32(c.rom_bank as u32);
    w.u32(c.ram_bank as u32);
    w.bool(c.bank_mode);
    w.bool(c.ram_enabled);
    w.bool(c.has_battery);
    w.bool(c.has_rtc);
    w.bool(c.rtc_selected);
    w.u8(c.rtc_register);
    w.raw(&c.rtc);
    w.raw(&c.rtc_latched);
    w.u8(c.rtc_latch);
    w.u32(c.rtc_cycles);
    w.bool(c.sram_dirty);
    w.u32(c.rom0_bank as u32);
    w.u8(c.mbc1_low);
    w.u8(c.mbc1_high);
    w.bool(c.mbc1_wiring_mbc1m);
    w.u8(c.mbc2_bank);
}

fn load_cartridge(r: &mut Reader) -> Result<Cartridge, String> {
    let title = r.str()?;
    let mbc = mbc_from_u8(r.u8()?)?;
    let cgb_flag = r.u8()?;
    let rom = r.bytes()?;
    let ram = r.bytes()?;
    let num_rom_banks = r.u32()? as usize;
    let num_ram_banks = r.u32()? as usize;
    let rom_bank = r.u32()? as usize;
    let ram_bank = r.u32()? as usize;
    let bank_mode = r.bool()?;
    let ram_enabled = r.bool()?;
    let has_battery = r.bool()?;
    let has_rtc = r.bool()?;
    let rtc_selected = r.bool()?;
    let rtc_register = r.u8()?;
    let rtc = r.array()?;
    let rtc_latched = r.array()?;
    let rtc_latch = r.u8()?;
    let rtc_cycles = r.u32()?;
    let sram_dirty = r.bool()?;
    let rom0_bank = r.u32()? as usize;
    let mbc1_low = r.u8()?;
    let mbc1_high = r.u8()?;
    let mbc1_wiring_mbc1m = r.bool()?;
    let mbc2_bank = r.u8()?;
    if rom.len() < 0x150 {
        return Err("save state cartridge ROM is too short".to_string());
    }
    if num_rom_banks == 0 {
        return Err("save state has zero ROM banks".to_string());
    }
    Ok(Cartridge {
        title,
        mbc,
        cgb_flag,
        rom,
        ram,
        num_rom_banks,
        num_ram_banks,
        rom_bank,
        rom0_bank,
        ram_bank,
        bank_mode,
        mbc1_low,
        mbc1_high,
        mbc1_wiring_mbc1m,
        mbc2_bank,
        ram_enabled,
        has_battery,
        has_rtc,
        rtc_selected,
        rtc_register,
        rtc,
        rtc_latched,
        rtc_latch,
        rtc_cycles,
        sram_dirty,
    })
}

fn save_fifo(w: &mut Writer, f: &Fifo) {
    for item in &f.items {
        w.u8(item.pixel);
        w.u8(item.palette);
        w.u8(item.priority);
        w.bool(item.bg_priority);
    }
    w.u8(f.read_end);
    w.u8(f.size);
}

fn load_fifo(r: &mut Reader) -> Result<Fifo, String> {
    let mut items = [FifoItem::default(); 8];
    for item in items.iter_mut() {
        item.pixel = r.u8()?;
        item.palette = r.u8()?;
        item.priority = r.u8()?;
        item.bg_priority = r.bool()?;
        if item.pixel > 3 || item.palette > 7 {
            return Err("save state has invalid PPU FIFO entry".to_string());
        }
    }
    let read_end = r.u8()?;
    let size = r.u8()?;
    if read_end >= 8 || size > 8 {
        return Err("save state has invalid PPU FIFO position".to_string());
    }
    Ok(Fifo {
        items,
        read_end,
        size,
    })
}

fn save_ppu(w: &mut Writer, p: &Ppu) {
    w.u8(p.ly);
    w.u8(p.mode);
    w.u32(p.dot);
    w.u32(p.mode_len);
    w.u32(p.mode2_len);
    w.u32(p.line_dot);
    w.u32(p.mode3_end_line_dot);
    w.bool(p.engine_tail);
    w.bool(p.first_line);
    w.u64(p.vblank_interrupts);
    w.raw(&p.frame_buffer);
    w.bool(p.cgb);
    w.bool(p.cgb_hw);
    w.raw(&p.bg_pal);
    w.raw(&p.obj_pal);
    w.u8(p.shadow_lcdc);
    w.u8(p.shadow_stat);
    w.u8(p.shadow_lyc);
    w.u8(p.shadow_wy);
    w.u8(p.shadow_wx);
    w.u8(p.pending_stat_mode);
    w.u8(p.stat_delay);

    save_fifo(w, &p.bg_fifo);
    save_fifo(w, &p.oam_fifo);
    w.u8(p.position_in_line);
    w.u8(p.window_y);
    w.u8(p.window_tile_x);
    w.u8(p.fetcher_y);
    w.u8(p.current_tile);
    w.u8(p.current_tile_attributes);
    w.raw(&p.current_tile_data);
    w.u8(p.fetcher_state);
    w.bool(p.last_tileset);
    w.u16(p.last_tile_index_address);
    w.u16(p.last_tile_data_address);
    w.u8(p.data_for_sel_glitch);
    w.bool(p.cgb_wx_glitch);
    w.bool(p.window_is_being_fetched);
    w.bool(p.line_has_fractional_scrolling);
    w.bool(p.insert_bg_pixel);
    w.bool(p.disable_window_pixel_insertion_glitch);
    w.bool(p.wx_triggered);
    w.bool(p.wy_triggered);
    w.bool(p.wy_just_checked);
    w.bool(p.wx_just_changed);
    w.bool(p.wx_166_interrupt_glitch);
    w.u8(p.tile_sel_glitch_ticks);
    w.u8(p.lcd_x);
    w.raw(&p.visible_objs);
    w.raw(&p.objects_x);
    w.raw(&p.objects_y);
    w.u8(p.n_visible_objs);
    w.u8(p.orig_n_visible_objs);
    w.u8(p.mode2_y_bus);
    w.u8(p.object_flags);
    w.raw(&p.object_tile_data);
    w.u16(p.object_low_line_address);
    w.bool(p.during_object_fetch);
    w.bool(p.object_fetch_aborted);
    w.u8(p.engine_phase.to_u8());
    w.u8(p.engine_wait);
}

fn load_ppu(r: &mut Reader) -> Result<Ppu, String> {
    let ly = r.u8()?;
    let mode = r.u8()?;
    let dot = r.u32()?;
    let mode_len = r.u32()?;
    let mode2_len = r.u32()?;
    let line_dot = r.u32()?;
    let mode3_end_line_dot = r.u32()?;
    let engine_tail = r.bool()?;
    let first_line = r.bool()?;
    let vblank_interrupts = r.u64()?;
    let frame_buffer = r.array()?;
    let cgb = r.bool()?;
    let cgb_hw = r.bool()?;
    let bg_pal = r.array()?;
    let obj_pal = r.array()?;
    let shadow_lcdc = r.u8()?;
    let shadow_stat = r.u8()?;
    let shadow_lyc = r.u8()?;
    let shadow_wy = r.u8()?;
    let shadow_wx = r.u8()?;
    let pending_stat_mode = r.u8()?;
    let stat_delay = r.u8()?;
    let bg_fifo = load_fifo(r)?;
    let oam_fifo = load_fifo(r)?;
    let position_in_line = r.u8()?;
    let window_y = r.u8()?;
    let window_tile_x = r.u8()?;
    let fetcher_y = r.u8()?;
    let current_tile = r.u8()?;
    let current_tile_attributes = r.u8()?;
    let current_tile_data = r.array()?;
    let fetcher_state = r.u8()?;
    let last_tileset = r.bool()?;
    let last_tile_index_address = r.u16()?;
    let last_tile_data_address = r.u16()?;
    let data_for_sel_glitch = r.u8()?;
    let cgb_wx_glitch = r.bool()?;
    let window_is_being_fetched = r.bool()?;
    let line_has_fractional_scrolling = r.bool()?;
    let insert_bg_pixel = r.bool()?;
    let disable_window_pixel_insertion_glitch = r.bool()?;
    let wx_triggered = r.bool()?;
    let wy_triggered = r.bool()?;
    let wy_just_checked = r.bool()?;
    let wx_just_changed = r.bool()?;
    let wx_166_interrupt_glitch = r.bool()?;
    let tile_sel_glitch_ticks = r.u8()?;
    let lcd_x = r.u8()?;
    let visible_objs = r.array()?;
    let objects_x = r.array()?;
    let objects_y = r.array()?;
    let n_visible_objs = r.u8()?;
    let orig_n_visible_objs = r.u8()?;
    let mode2_y_bus = r.u8()?;
    let object_flags = r.u8()?;
    let object_tile_data = r.array()?;
    let object_low_line_address = r.u16()?;
    let during_object_fetch = r.bool()?;
    let object_fetch_aborted = r.bool()?;
    let engine_phase = EnginePhase::from_u8(r.u8()?);
    let engine_wait = r.u8()?;

    if ly > 154 {
        return Err(format!("save state has invalid LY {ly}"));
    }
    if mode > 3 {
        return Err(format!("save state has invalid PPU mode {mode}"));
    }
    if mode2_len != 76 && mode2_len != 80 {
        return Err("save state has invalid mode-2 length".to_string());
    }
    if line_dot > 456 {
        return Err(format!("save state has invalid line dot {line_dot}"));
    }
    if mode_len > 456 {
        return Err(format!("save state has invalid mode length {mode_len}"));
    }
    if mode == 3 {
        if mode_len != 0 || dot > 1000 {
            return Err(format!("save state has invalid PPU dot {dot}"));
        }
    } else if mode_len == 0 {
        if dot != 0 {
            return Err(format!("save state has invalid PPU dot {dot}"));
        }
    } else if dot >= mode_len {
        return Err(format!(
            "save state has invalid PPU dot {dot} for mode length {mode_len}"
        ));
    }
    if fetcher_state > 6 {
        return Err(format!(
            "save state has invalid fetcher state {fetcher_state}"
        ));
    }
    if n_visible_objs > 10 || orig_n_visible_objs > 10 {
        return Err("save state has more than 10 scanline sprites".to_string());
    }
    if visible_objs.iter().any(|&o| o >= 40) {
        return Err("save state has invalid sprite index".to_string());
    }
    if lcd_x > 160 {
        return Err("save state has invalid LCD x position".to_string());
    }
    if pending_stat_mode != 0xFF && pending_stat_mode > 3 || stat_delay > 4 {
        return Err("save state has invalid pending STAT update".to_string());
    }
    if tile_sel_glitch_ticks > 8 || engine_wait > 8 {
        return Err("save state has invalid PPU engine timing".to_string());
    }

    Ok(Ppu {
        ly,
        mode,
        dot,
        mode_len,
        mode2_len,
        line_dot,
        mode3_end_line_dot,
        prev_lcdc: shadow_lcdc,
        lcdc_change_dot: u32::MAX,
        engine_tail,
        first_line,
        vblank_interrupts,
        frame_buffer,
        cgb,
        cgb_hw,
        bg_pal,
        obj_pal,
        rgb_buffer: vec![0; 160 * 144 * 3],
        shadow_lcdc,
        shadow_stat,
        shadow_lyc,
        shadow_wy,
        shadow_wx,
        pending_stat_mode,
        stat_delay,
        recent: [crate::devices::ppu::RecentPixel::default(); 3],
        recent_count: 0,
        bg_fifo,
        oam_fifo,
        position_in_line,
        window_y,
        window_tile_x,
        fetcher_y,
        current_tile,
        current_tile_attributes,
        current_tile_data,
        fetcher_state,
        last_tileset,
        last_tile_index_address,
        last_tile_data_address,
        data_for_sel_glitch,
        cgb_wx_glitch,
        window_is_being_fetched,
        line_has_fractional_scrolling,
        insert_bg_pixel,
        disable_window_pixel_insertion_glitch,
        wx_triggered,
        wy_triggered,
        wy_just_checked,
        wx_just_changed,
        wx_166_interrupt_glitch,
        tile_sel_glitch_ticks,
        lcd_x,
        visible_objs,
        objects_x,
        objects_y,
        n_visible_objs,
        orig_n_visible_objs,
        mode2_y_bus,
        object_flags,
        object_tile_data,
        object_low_line_address,
        during_object_fetch,
        object_fetch_aborted,
        engine_phase,
        engine_wait,
        pal_glitch_active: false,
        pal_glitch_off: 0,
        pal_glitch_value: 0,
        pal_glitch_dot: 0,
    })
}

fn save_timer(w: &mut Writer, t: &Timer) {
    w.u16(t.div_counter);
    w.u64(t.abs_cycles);
    w.u64(t.reload_deadline);
    w.u8(t.reload_value);
    w.bool(t.reload_pending);
    w.u64(t.reloaded_at);
}

fn load_timer(r: &mut Reader) -> Result<Timer, String> {
    Ok(Timer {
        div_counter: r.u16()?,
        abs_cycles: r.u64()?,
        reload_deadline: r.u64()?,
        reload_value: r.u8()?,
        reload_pending: r.bool()?,
        reloaded_at: r.u64()?,
        serial_edges: 0,
        serial_edges_fast: 0,
    })
}

fn save_envelope(w: &mut Writer, e: &Envelope) {
    w.u8(e.volume);
    w.bool(e.up);
    w.u8(e.period);
    w.u8(e.timer);
}

fn load_envelope(r: &mut Reader) -> Result<Envelope, String> {
    let volume = r.u8()?;
    let up = r.bool()?;
    let period = r.u8()?;
    let timer = r.u8()?;
    if volume > 15 || period > 7 || timer > 7 {
        return Err("save state has invalid APU envelope".to_string());
    }
    Ok(Envelope {
        volume,
        up,
        period,
        timer,
    })
}

fn save_square(w: &mut Writer, s: &Square) {
    w.u8(s.duty);
    w.u32(s.freq_timer);
    w.u16(s.freq);
    w.u8(s.phase);
    w.u16(s.length);
    w.bool(s.length_enable);
    save_envelope(w, &s.env);
    w.u8(s.sweep_period);
    w.bool(s.sweep_negate);
    w.u8(s.sweep_shift);
    w.u8(s.sweep_timer);
    w.bool(s.sweep_enabled);
    w.bool(s.on);
}

fn load_square(r: &mut Reader) -> Result<Square, String> {
    let duty = r.u8()?;
    let freq_timer = r.u32()?;
    let freq = r.u16()?;
    let phase = r.u8()?;
    let length = r.u16()?;
    let length_enable = r.bool()?;
    let env = load_envelope(r)?;
    let sweep_period = r.u8()?;
    let sweep_negate = r.bool()?;
    let sweep_shift = r.u8()?;
    let sweep_timer = r.u8()?;
    let sweep_enabled = r.bool()?;
    let on = r.bool()?;
    if duty > 3
        || phase > 7
        || freq > 0x7FF
        || sweep_period > 7
        || sweep_shift > 7
        || sweep_timer > 8
    {
        return Err("save state has invalid square channel state".to_string());
    }
    Ok(Square {
        duty,
        freq_timer,
        freq,
        phase,
        length,
        length_enable,
        env,
        sweep_period,
        sweep_negate,
        sweep_shift,
        sweep_timer,
        sweep_enabled,
        on,
    })
}

fn save_wave(w: &mut Writer, s: &Wave) {
    w.u32(s.freq_timer);
    w.u16(s.freq);
    w.u8(s.phase);
    w.u16(s.length);
    w.bool(s.length_enable);
    w.u8(s.volume_shift);
    w.bool(s.dac_on);
    w.bool(s.on);
}

fn load_wave(r: &mut Reader) -> Result<Wave, String> {
    let freq_timer = r.u32()?;
    let freq = r.u16()?;
    let phase = r.u8()?;
    let length = r.u16()?;
    let length_enable = r.bool()?;
    let volume_shift = r.u8()?;
    let dac_on = r.bool()?;
    let on = r.bool()?;
    if freq > 0x7FF || phase > 31 || volume_shift > 3 {
        return Err("save state has invalid wave channel state".to_string());
    }
    Ok(Wave {
        freq_timer,
        freq,
        phase,
        length,
        length_enable,
        volume_shift,
        dac_on,
        on,
    })
}

fn save_noise(w: &mut Writer, s: &Noise) {
    w.u32(s.freq_timer);
    w.u8(s.divisor);
    w.u8(s.shift);
    w.bool(s.width);
    w.u16(s.lfsr);
    w.u16(s.length);
    w.bool(s.length_enable);
    save_envelope(w, &s.env);
    w.bool(s.on);
}

fn load_noise(r: &mut Reader) -> Result<Noise, String> {
    let freq_timer = r.u32()?;
    let divisor = r.u8()?;
    let shift = r.u8()?;
    let width = r.bool()?;
    let lfsr = r.u16()?;
    let length = r.u16()?;
    let length_enable = r.bool()?;
    let env = load_envelope(r)?;
    let on = r.bool()?;
    if divisor > 15 || shift > 7 || lfsr > 0x7FFF {
        return Err("save state has invalid noise channel state".to_string());
    }
    Ok(Noise {
        freq_timer,
        divisor,
        shift,
        width,
        lfsr,
        length,
        length_enable,
        env,
        on,
    })
}

fn save_apu(w: &mut Writer, a: &Apu) {
    w.bool(a.power);
    w.u32(a.cycle_accum);
    w.u32(a.frame_accum);
    w.u32(a.frame_step_n);
    save_square(w, &a.ch1);
    save_square(w, &a.ch2);
    save_wave(w, &a.ch3);
    save_noise(w, &a.ch4);
}

fn load_apu(r: &mut Reader) -> Result<Apu, String> {
    // The audio buffer is deliberately not serialized; a fresh empty buffer is
    // installed on load so stale audio never leaks into the restored stream.
    let power = r.bool()?;
    let cycle_accum = r.u32()?;
    let frame_accum = r.u32()?;
    let frame_step_n = r.u32()?;
    let ch1 = load_square(r)?;
    let ch2 = load_square(r)?;
    let ch3 = load_wave(r)?;
    let ch4 = load_noise(r)?;
    if cycle_accum >= 512 || frame_accum >= 8192 || frame_step_n > 7 {
        return Err("save state has invalid APU timing state".to_string());
    }
    Ok(Apu {
        buffer: AudioBuffer::new(),
        power,
        cycle_accum,
        frame_accum,
        frame_step_n,
        ch1,
        ch2,
        ch3,
        ch4,
        produced: 0,
    })
}

fn save_bus(w: &mut Writer, b: &Bus) {
    save_cartridge(w, &b.cart);
    w.raw(&b.wram);
    w.raw(&b.vram);
    w.raw(&b.oam);
    w.raw(&b.io);
    w.raw(&b.hram);
    w.u8(b.ie);
    w.u8(b.joypad.state);
    w.bool(b.is_cgb);
    w.bool(b.double_speed);
    w.u32(b.dev_accum);
    save_ppu(w, &b.ppu);
    save_timer(w, &b.timer);
    save_apu(w, &b.apu);
    w.bytes(&b.serial_buf);
    w.u16(b.dma_source);
    w.u8(b.dma_next);
    w.bool(b.dma_restarting);
    w.u32(b.dma_phase);
    w.u8(b.serial_bits);
    w.u8(b.serial_out);
    w.bool(b.hdma_active);
    w.bool(b.hdma_hblank);
    w.u16(b.hdma_len);
    w.u32(b.hdma_src as u32);
    w.u32(b.hdma_dst as u32);
    w.bool(b.hdma_done_this_hblank);
}

fn load_bus(r: &mut Reader) -> Result<Bus, String> {
    let mut bus = Bus {
        cart: load_cartridge(r)?,
        wram: r.array()?,
        vram: r.array()?,
        oam: r.array()?,
        io: r.array()?,
        hram: r.array()?,
        ie: r.u8()?,
        joypad: Joypad { state: r.u8()? },
        is_cgb: r.bool()?,
        double_speed: r.bool()?,
        dev_accum: r.u32()?,
        ppu: load_ppu(r)?,
        timer: load_timer(r)?,
        apu: load_apu(r)?,
        serial_buf: r.bytes()?,
        dma_source: r.u16()?,
        dma_next: r.u8()?,
        dma_restarting: r.bool()?,
        dma_phase: r.u32()?,
        serial_bits: r.u8()?,
        serial_out: r.u8()?,
        hdma_active: r.bool()?,
        hdma_hblank: r.bool()?,
        hdma_len: r.u16()?,
        hdma_src: r.u32()? as usize,
        hdma_dst: r.u32()? as usize,
        hdma_done_this_hblank: r.bool()?,
    };
    bus.ppu.cgb_hw = bus.is_cgb;
    Ok(bus)
}

/// Serialize the full CPU + bus state into a self-contained byte vector.
pub(crate) fn save_state(cpu: &Cpu, bus: &Bus) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(STATE_MAGIC);
    w.u32(STATE_VERSION);
    save_cpu(&mut w, cpu);
    save_bus(&mut w, bus);
    w.into_bytes()
}

/// Validate and restore a state produced by [`save_state`], replacing the CPU
/// and bus in place. Returns an error on any malformed, truncated, or
/// oversize input without modifying either system.
pub(crate) fn load_state(cpu: &mut Cpu, bus: &mut Bus, data: &[u8]) -> Result<(), String> {
    if data.len() < 8 {
        return Err("save state too short".to_string());
    }
    if &data[0..4] != STATE_MAGIC {
        return Err("bad save state magic".to_string());
    }
    let version = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    if version != STATE_VERSION {
        return Err(format!("unsupported save state version {version}"));
    }
    let mut r = Reader::new(&data[8..]);
    let new_cpu = load_cpu(&mut r)?;
    let new_bus = load_bus(&mut r)?;
    r.finish()?;
    *cpu = new_cpu;
    *bus = new_bus;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_out_survives_a_bus_round_trip() {
        let mut bus = Bus::new(Cartridge::load(&[0u8; 0x8000]).unwrap());
        bus.io[0x02] = 0x81;
        bus.serial_bits = 3;
        bus.serial_out = 0xA5;
        let mut w = Writer::new();
        save_bus(&mut w, &bus);
        let mut r = Reader::new(w.as_bytes());
        let restored = load_bus(&mut r).unwrap();
        r.finish().unwrap();
        assert_eq!(restored.serial_bits, 3);
        assert_eq!(restored.serial_out, 0xA5);
    }

    #[test]
    fn ppu_state_round_trips_and_validates_engine_fields() {
        let mut io = [0u8; 0x80];
        io[0x40] = 0x91;
        let mut vram = [0u8; 0x4000];
        let mut oam = [0u8; 0xA0];
        let mut ppu = Ppu::new();
        ppu.boot_start(&mut io);
        ppu.step(80, &mut io, &mut vram, &mut oam); // mode 3, engine running
        let mut w = Writer::new();
        save_ppu(&mut w, &ppu);
        let mut r = Reader::new(w.as_bytes());
        let restored = load_ppu(&mut r).unwrap();
        r.finish().unwrap();
        assert_eq!(restored.mode, 3);
        assert_eq!(restored.dot, ppu.dot);
        assert_eq!(restored.position_in_line, ppu.position_in_line);

        let mut bad = Ppu::new();
        bad.mode = 3;
        bad.dot = 9999;
        let mut w = Writer::new();
        save_ppu(&mut w, &bad);
        let mut r = Reader::new(w.as_bytes());
        assert!(
            load_ppu(&mut r).is_err(),
            "huge mode-3 dot must be rejected"
        );

        let mut bad = Ppu::new();
        bad.bg_fifo.size = 9;
        let mut w = Writer::new();
        save_ppu(&mut w, &bad);
        let mut r = Reader::new(w.as_bytes());
        assert!(load_ppu(&mut r).is_err(), "oversized FIFO must be rejected");

        let mut bad = Ppu::new();
        bad.n_visible_objs = 11;
        let mut w = Writer::new();
        save_ppu(&mut w, &bad);
        let mut r = Reader::new(w.as_bytes());
        assert!(load_ppu(&mut r).is_err(), "11 objects must be rejected");
    }
}

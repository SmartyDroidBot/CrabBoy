//! Full-machine save states in a hand-rolled binary format.
//!
//! A state is `b"CBSV"` (4-byte magic) + a little-endian u32 version, followed
//! by the serialized [`Cpu`] and then the [`Bus`]. All lengths are little-endian
//! u32-prefixed so a reader can bounds-check every field; loading validates the
//! magic, version, and every field, and never panics on malformed input.

use crate::bus::Bus;
use crate::cartridge::{Cartridge, MbcType};
use crate::cpu::Cpu;
use crate::devices::apu::{Apu, Envelope, Noise, Square, Wave};
use crate::devices::joypad::Joypad;
use crate::devices::ppu::{Ppu, RowPixel, Sprite, SCREEN_H, SCREEN_W};
use crate::devices::timer::Timer;
use emu_core::audio::AudioBuffer;

/// Magic header identifying a CrabBoy save state.
pub const STATE_MAGIC: &[u8; 4] = b"CBSV";
/// Current save-state format version.
pub const STATE_VERSION: u32 = 5;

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

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Writer { buf: Vec::new() }
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn bool(&mut self, v: bool) {
        self.buf.push(v as u8);
    }
    fn raw(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }
    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.raw(v);
    }
    fn str(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "save state length overflow".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "save state truncated".to_string())?;
        self.pos = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let b = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(b);
        Ok(a)
    }
    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.u32()? as usize;
        if n > self.data.len() - self.pos {
            return Err("save state length prefix exceeds remaining data".to_string());
        }
        Ok(self.take(n)?.to_vec())
    }
    fn str(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|_| "invalid UTF-8 in save state".to_string())
    }
    fn finish(&self) -> Result<(), String> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(format!(
                "save state has {} trailing bytes",
                self.data.len() - self.pos
            ))
        }
    }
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
    let rtc = r.fixed()?;
    let rtc_latched = r.fixed()?;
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

fn save_sprite(w: &mut Writer, s: &Sprite) {
    w.u16(s.x as u16);
    w.u8(s.y);
    w.u8(s.tile);
    w.u8(s.attr);
    w.u8(s.height);
}

fn load_sprite(r: &mut Reader) -> Result<Sprite, String> {
    Ok(Sprite {
        x: r.u16()? as i16,
        y: r.u8()?,
        tile: r.u8()?,
        attr: r.u8()?,
        height: r.u8()?,
    })
}

fn save_ppu(w: &mut Writer, p: &Ppu) {
    w.u8(p.ly);
    w.u8(p.mode);
    w.u32(p.dot);
    w.u32(p.mode_len);
    w.u32(p.mode3_x0 as u32);
    w.u8(p.scx_low);
    w.u32(p.rendered_x as u32);
    for s in &p.line_sprites {
        save_sprite(w, s);
    }
    w.u32(p.line_sprite_count as u32);
    w.u64(p.vblank_interrupts);
    w.raw(&p.frame_buffer);
    w.bool(p.cgb);
    w.raw(&p.bg_pal);
    w.raw(&p.obj_pal);
    w.bool(p.win_wy_triggered);
    w.bool(p.win_wx_triggered);
    w.u32(p.win_current_wy as u32);
    w.u32(p.win_current_wx as u32);
    w.u32(p.last_y as u32);
    w.u32(p.last_x as u32);
    w.u8(p.shadow_lcdc);
    w.u8(p.shadow_stat);
    w.u8(p.shadow_lyc);
    w.u8(p.shadow_wy);
    w.u8(p.shadow_wx);
    w.u8(p.shadow_scx);
    w.u8(p.pending_stat_mode);
    w.u8(p.stat_delay);
    w.bool(p.first_line);
    for p in &p.line_sprite_penalty {
        w.u8(*p as u8);
    }
    w.u32(p.render_time);
    w.bool(p.pixel_overflow);
    w.u32(p.mode2_len);
    w.u32(p.fetch_hist.len() as u32);
    for &(t, regs) in &p.fetch_hist {
        w.u32(t);
        w.u8(regs.lcdc);
        w.u8(regs.scx);
        w.u8(regs.scy);
    }
}

fn load_ppu(r: &mut Reader) -> Result<Ppu, String> {
    let ly = r.u8()?;
    let mode = r.u8()?;
    let dot = r.u32()?;
    let mode_len = r.u32()?;
    let mode3_x0 = r.u32()? as i32;
    let scx_low = r.u8()?;
    let rendered_x = r.u32()? as i32;
    let mut line_sprites = [Sprite::default(); 10];
    for s in line_sprites.iter_mut() {
        *s = load_sprite(r)?;
    }
    let line_sprite_count = r.u32()? as usize;
    let vblank_interrupts = r.u64()?;
    let frame_buffer = r.fixed()?;
    let cgb = r.bool()?;
    let bg_pal = r.fixed()?;
    let obj_pal = r.fixed()?;
    let win_wy_triggered = r.bool()?;
    let win_wx_triggered = r.bool()?;
    let win_current_wy = r.u32()? as i32;
    let win_current_wx = r.u32()? as i32;
    let last_y = r.u32()? as i32;
    let last_x = r.u32()? as i32;
    let shadow_lcdc = r.u8()?;
    let shadow_stat = r.u8()?;
    let shadow_lyc = r.u8()?;
    let shadow_wy = r.u8()?;
    let shadow_wx = r.u8()?;
    let shadow_scx = r.u8()?;
    let pending_stat_mode = r.u8()?;
    let stat_delay = r.u8()?;
    let first_line = r.bool()?;
    let mut line_sprite_penalty = [0u32; 10];
    for p in line_sprite_penalty.iter_mut() {
        *p = r.u8()? as u32;
    }
    let render_time = r.u32()?;
    let pixel_overflow = r.bool()?;
    let mode2_len = r.u32()?;
    let hist_len = r.u32()? as usize;
    if hist_len > 4096 {
        return Err("save state has too many PPU fetch history entries".to_string());
    }
    let mut fetch_hist = Vec::with_capacity(hist_len);
    let mut last_t = None;
    for _ in 0..hist_len {
        let t = r.u32()?;
        let regs = crate::devices::ppu::FetchRegs {
            lcdc: r.u8()?,
            scx: r.u8()?,
            scy: r.u8()?,
        };
        if t > render_time || last_t.is_some_and(|prev| t <= prev) {
            return Err("save state has invalid PPU fetch history".to_string());
        }
        last_t = Some(t);
        fetch_hist.push((t, regs));
    }

    if line_sprite_count > line_sprites.len() {
        return Err("save state has more than 10 scanline sprites".to_string());
    }
    if ly > 154 {
        return Err(format!("save state has invalid LY {ly}"));
    }
    if mode > 3 {
        return Err(format!("save state has invalid PPU mode {mode}"));
    }
    if mode_len > 456 {
        return Err(format!("save state has invalid mode length {mode_len}"));
    }
    if mode_len == 0 {
        if dot != 0 {
            return Err(format!("save state has invalid PPU dot {dot}"));
        }
    } else if dot >= mode_len {
        return Err(format!(
            "save state has invalid PPU dot {dot} for mode length {mode_len}"
        ));
    }
    if !(-7..=0).contains(&mode3_x0) || scx_low > 7 || !(0..=SCREEN_W as i32).contains(&rendered_x)
    {
        return Err("save state has invalid mode-3 position".to_string());
    }
    if mode == 3 {
        let penalties = line_sprite_penalty[..line_sprite_count].iter().sum::<u32>();
        let overlap = if penalties > 0 { 3 } else { 0 };
        let expected = 172 + (-mode3_x0) as u32 + penalties - overlap;
        if mode_len != expected {
            return Err("save state has inconsistent mode-3 length".to_string());
        }
    }
    if mode2_len != 76 && mode2_len != 80 {
        return Err("save state has invalid mode-2 length".to_string());
    }
    if line_sprite_penalty.iter().any(|&p| p > 11) {
        return Err("save state has invalid sprite fetch penalty".to_string());
    }
    if !(0..=154).contains(&last_y) || !(0..=SCREEN_W as i32).contains(&last_x) {
        return Err("save state has invalid window span position".to_string());
    }
    if pending_stat_mode != 0xFF && pending_stat_mode > 3 || stat_delay > 4 {
        return Err("save state has invalid pending STAT update".to_string());
    }

    Ok(Ppu {
        ly,
        mode,
        dot,
        mode_len,
        mode3_x0,
        scx_low,
        rendered_x,
        line_sprites,
        line_sprite_penalty,
        line_sprite_count,
        vblank_interrupts,
        frame_buffer,
        cgb,
        cgb_hw: cgb,
        bg_pal,
        obj_pal,
        rgb_buffer: vec![0; SCREEN_W * SCREEN_H * 3],
        row: [RowPixel::default(); SCREEN_W],
        win_wy_triggered,
        win_wx_triggered,
        win_current_wy,
        win_current_wx,
        last_y,
        last_x,
        shadow_lcdc,
        shadow_stat,
        shadow_lyc,
        shadow_wy,
        shadow_wx,
        shadow_scx,
        pending_stat_mode,
        stat_delay,
        render_time,
        pixel_overflow,
        mode2_len,
        fetch_hist,
        first_line,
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
        wram: r.fixed()?,
        vram: r.fixed()?,
        oam: r.fixed()?,
        io: r.fixed()?,
        hram: r.fixed()?,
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
    w.buf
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
        let mut r = Reader::new(&w.buf);
        let restored = load_bus(&mut r).unwrap();
        r.finish().unwrap();
        assert_eq!(restored.serial_bits, 3);
        assert_eq!(restored.serial_out, 0xA5);
    }

    #[test]
    fn ppu_state_rejects_impossible_sprite_count_and_dot() {
        let mut io = [0u8; 0x80];
        io[0x40] = 0x91;
        let mut ppu = Ppu::new();
        ppu.boot_start(&mut io);
        ppu.step(80, &mut io, &mut [0u8; 0x4000], &mut [0u8; 0xA0]); // in mode 3

        let mut w = Writer::new();
        save_ppu(&mut w, &ppu);
        let mut r = Reader::new(&w.buf);
        assert!(load_ppu(&mut r).is_ok(), "valid PPU state loads");

        // ly (1) + mode (1) + dot (4) + mode_len (4) + mode3_x0 (4) +
        // scx_low (1) + rendered_x (4) + 10 sprites * 6 bytes, then
        // line_sprite_count.
        let count_off = 1 + 1 + 4 + 4 + 4 + 1 + 4 + 10 * 6;
        let mut bad = w.buf.clone();
        bad[count_off..count_off + 4].copy_from_slice(&11u32.to_le_bytes());
        let mut r = Reader::new(&bad);
        assert!(load_ppu(&mut r).is_err(), "11 sprites must be rejected");

        let mut bad = w.buf.clone();
        bad[2..6].copy_from_slice(&u32::MAX.to_le_bytes()); // dot
        let mut r = Reader::new(&bad);
        assert!(load_ppu(&mut r).is_err(), "huge dot must be rejected");
    }
}

//! Game Boy PPU: dot-timed mode machine with span-based pixel rendering.
//!
//! Timing follows the hardware (and mGBA's behavioural model): mode 2 lasts 80
//! dots, mode 3 lasts `172 + 6 * sprites + (SCX & 7)` dots with the first pixel
//! appearing `5 + (SCX & 7)` dots after mode 3 starts, and mode 0 fills the rest
//! of the 456-dot line. Mode 1 has the line-153/154 quirks where LY reads 153
//! for 8 dots and 0 for 448 dots before the next frame.

pub const SCREEN_W: usize = 160;
pub const SCREEN_H: usize = 144;

const LINE_LEN: u32 = 456;
const MODE2_LEN: u32 = 80;
const MODE3_BASE: u32 = 172;
#[cfg(test)]
const MODE0_BASE: u32 = 204;
const BOOT_LINE154_LY0_LEN: u32 = 448;
const BOOT_LINE153_LEN: u32 = 8;

const LCDC_ENABLE: u8 = 0x80;
const LCDC_BG_ENABLE: u8 = 0x01;
const LCDC_OBJ_ENABLE: u8 = 0x02;
const LCDC_OBJ_SIZE: u8 = 0x04;
const LCDC_BG_MAP: u8 = 0x08;
const LCDC_TILE_DATA: u8 = 0x10;
const LCDC_WIN_ENABLE: u8 = 0x20;
const LCDC_WIN_MAP: u8 = 0x40;

#[inline]
fn stat_asserted(stat: u8) -> bool {
    if stat & 0x40 != 0 && stat & 0x04 != 0 {
        return true;
    }
    match stat & 3 {
        0 => stat & 0x08 != 0,
        1 => stat & 0x10 != 0,
        2 => stat & 0x20 != 0,
        _ => false,
    }
}

#[inline]
fn in_window(lcdc: u8, wx: u8) -> bool {
    lcdc & LCDC_WIN_ENABLE != 0 && wx < 167
}

/// Flat sprite fetch cost in T-cycles.
const SPRITE_FETCH_COST: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sprite {
    pub x: i16,
    pub y: u8,
    pub tile: u8,
    pub attr: u8,
    pub height: u8,
}

impl Default for Sprite {
    fn default() -> Self {
        Sprite {
            x: 0,
            y: 0,
            tile: 0,
            attr: 0,
            height: 8,
        }
    }
}

/// Register values sampled by the background tile fetcher.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FetchRegs {
    pub(crate) lcdc: u8,
    pub(crate) scx: u8,
    pub(crate) scy: u8,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct RowPixel {
    pub(crate) color: u8,
    pub(crate) pal: u8,
    pub(crate) is_obj: bool,
    pub(crate) bg_prio: bool,
}

pub struct Ppu {
    /// Internal LY: 0..=143 visible, 144..=153 VBlank lines, 154 is the quirk
    /// line where the LY register already reads 0.
    pub ly: u8,
    /// Internal mode: 0 HBlank, 1 VBlank, 2 OAM search, 3 drawing.
    pub mode: u8,
    /// T-cycles elapsed in the current mode.
    pub dot: u32,
    pub(crate) mode_len: u32,
    /// Starting x for mode 3 (`-(SCX & 7)` captured when mode 3 starts).
    pub(crate) mode3_x0: i32,
    /// The fine X scroll (SCX bits 0-2) latched at mode 3 start.
    pub(crate) scx_low: u8,
    pub(crate) rendered_x: i32,
    pub(crate) line_sprites: [Sprite; 10],
    /// Per-sprite mode 3 penalty (alignment wait plus 6-dot fetch cost).
    pub(crate) line_sprite_penalty: [u32; 10],
    pub line_sprite_count: usize,
    pub vblank_interrupts: u64,
    pub frame_buffer: [u8; SCREEN_W * SCREEN_H],
    /// True when rendering with CGB colour semantics.
    pub cgb: bool,
    /// True on CGB hardware even when running a monochrome cartridge in
    /// DMG compatibility mode (which selects boot compatibility colours).
    pub cgb_hw: bool,
    /// Background palette RAM: 8 palettes × 4 colours × 2 bytes (RGB555).
    pub(crate) bg_pal: [u8; 64],
    /// Object palette RAM: 8 palettes × 4 colours × 2 bytes (RGB555).
    pub(crate) obj_pal: [u8; 64],
    /// Full-colour RGB888 framebuffer (SCREEN_W * SCREEN_H * 3 bytes).
    pub(crate) rgb_buffer: Vec<u8>,
    pub(crate) row: [RowPixel; SCREEN_W],
    // Window line-counter state, following mGBA's span renderer.
    pub(crate) win_wy_triggered: bool,
    pub(crate) win_wx_triggered: bool,
    pub(crate) win_current_wy: i32,
    pub(crate) win_current_wx: i32,
    pub(crate) last_y: i32,
    pub(crate) last_x: i32,
    // Shadow copies of registers to detect CPU writes at step boundaries.
    pub(crate) shadow_lcdc: u8,
    pub(crate) shadow_stat: u8,
    pub(crate) shadow_lyc: u8,
    pub(crate) shadow_wy: u8,
    pub(crate) shadow_wx: u8,
    pub(crate) shadow_scx: u8,
    /// Internal mode/LY transitions update the STAT mode bits and the LYC
    /// coincidence flag 4 T-cycles later. 0xFF means no update pending.
    pub(crate) pending_stat_mode: u8,
    pub(crate) stat_delay: u8,
    /// Time since the current line's mode 3 began. The pixel pipeline can run
    /// a few dots past the mode change boundary; STAT and the OAM/VRAM locks
    /// still follow `mode`/`dot`.
    pub(crate) render_time: u32,
    pub(crate) pixel_overflow: bool,
    /// Mode 2 duration for the current line (76 on line 0 after VBlank).
    pub(crate) mode2_len: u32,
    /// Register write history for the current line's pixel pipeline, keyed
    /// by `render_time`.
    pub(crate) fetch_hist: Vec<(u32, FetchRegs)>,

    /// Right after LCD enable, line 0 runs in mode 0 and jumps straight to
    /// mode 3, skipping mode 2, with STAT updated without the usual 4-dot lag.
    pub(crate) first_line: bool,
}

impl Ppu {
    pub fn new() -> Ppu {
        Ppu {
            ly: 0,
            mode: 0,
            dot: 0,
            mode_len: 0,
            mode3_x0: 0,
            scx_low: 0,
            rendered_x: 0,
            line_sprites: [Sprite::default(); 10],
            line_sprite_penalty: [0; 10],
            line_sprite_count: 0,
            vblank_interrupts: 0,
            frame_buffer: [0; SCREEN_W * SCREEN_H],
            cgb: false,
            cgb_hw: false,
            bg_pal: [0; 64],
            obj_pal: [0; 64],
            rgb_buffer: vec![0; SCREEN_W * SCREEN_H * 3],
            row: [RowPixel::default(); SCREEN_W],
            win_wy_triggered: false,
            win_wx_triggered: false,
            win_current_wy: 0,
            win_current_wx: 0,
            last_y: SCREEN_H as i32,
            last_x: 0,
            shadow_lcdc: 0,
            shadow_stat: 0,
            shadow_lyc: 0,
            shadow_wy: 0,
            shadow_wx: 0,
            shadow_scx: 0,
            pending_stat_mode: 0xFF,
            stat_delay: 0,
            render_time: 0,
            pixel_overflow: false,
            mode2_len: MODE2_LEN,
            fetch_hist: Vec::new(),
            first_line: false,
        }
    }

    /// Put the PPU at the state the boot ROM leaves it in: start of mode 2 on
    /// line 0, with the LCD running and registers synchronised.
    pub(crate) fn boot_start(&mut self, io: &mut [u8; 0x80]) {
        self.ly = 0;
        self.mode = 2;
        self.mode_len = MODE2_LEN;
        self.dot = 0;
        self.mode3_x0 = 0;
        self.rendered_x = 0;
        self.line_sprite_count = 0;
        io[0x44] = 0;
        let stat = (io[0x41] & 0x78) | 0x02;
        io[0x41] = stat;
        self.shadow_lcdc = io[0x40];
        self.shadow_stat = stat;
        self.shadow_lyc = io[0x45];
        self.shadow_wy = io[0x4A];
        self.shadow_wx = io[0x4B];
        self.shadow_scx = io[0x43];
        self.scx_low = io[0x43] & 7;
        self.first_line = false;
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        self.render_time = 0;
        self.pixel_overflow = false;
        self.mode2_len = MODE2_LEN;
        self.fetch_hist.clear();
        self.reset_window_frame();
    }

    fn fetch_regs(io: &[u8; 0x80]) -> FetchRegs {
        FetchRegs {
            lcdc: io[0x40],
            scx: io[0x43],
            scy: io[0x42],
        }
    }

    fn record_fetch_regs(&mut self, io: &[u8; 0x80]) {
        let regs = Self::fetch_regs(io);
        if self
            .fetch_hist
            .last()
            .is_some_and(|(_, last)| *last == regs)
        {
            return;
        }
        let t = self.render_time;
        if self
            .fetch_hist
            .last()
            .is_some_and(|(last_t, _)| *last_t == t)
        {
            self.fetch_hist.pop();
        }
        self.fetch_hist.push((t, regs));
    }

    fn regs_at(&self, t: u32, fallback: &[u8; 0x80]) -> FetchRegs {
        let mut out = self
            .fetch_hist
            .first()
            .map(|(_, r)| *r)
            .unwrap_or_else(|| Self::fetch_regs(fallback));
        for &(ts, regs) in &self.fetch_hist {
            if ts <= t {
                out = regs;
            } else {
                break;
            }
        }
        out
    }

    /// Resolve the address of a palette register (0xFF68–0xFF6B) read.
    pub(crate) fn read_pal_reg(&self, addr: u16, io: &[u8; 0x80]) -> u8 {
        let index = match addr {
            0xFF68 => io[0x68] & 0x3F,
            0xFF69 => {
                if !self.cgb {
                    return 0xFF;
                }
                let i = io[0x68] & 0x3F;
                return self.bg_pal[i as usize];
            }
            0xFF6A => io[0x6A] & 0x3F,
            0xFF6B => {
                if !self.cgb {
                    return 0xFF;
                }
                let i = io[0x6A] & 0x3F;
                return self.obj_pal[i as usize];
            }
            _ => 0,
        };
        // 0xFF68 / 0xFF6A return the current index.
        index | 0x40 | 0x80
    }

    pub(crate) fn write_bg_pal(&mut self, value: u8, io: &mut [u8; 0x80]) {
        let i = io[0x68] & 0x3F;
        if self.cgb && self.mode != 3 {
            self.bg_pal[i as usize] = value;
        }
        if io[0x68] & 0x80 != 0 {
            io[0x68] = 0x80 | ((i + 1) & 0x3F);
        }
    }

    pub(crate) fn write_obj_pal(&mut self, value: u8, io: &mut [u8; 0x80]) {
        let i = io[0x6A] & 0x3F;
        if self.cgb && self.mode != 3 {
            self.obj_pal[i as usize] = value;
        }
        if io[0x6A] & 0x80 != 0 {
            io[0x6A] = 0x80 | ((i + 1) & 0x3F);
        }
    }

    /// DMG palette register write (`BGP`, `OBP0`, `OBP1`). A write landing on
    /// the dot where a pixel is being rendered makes that pixel use the OR of
    /// the previous and new register bytes.
    pub(crate) fn write_dmg_palette(&mut self, addr: u16, value: u8, io: &mut [u8; 0x80]) {
        let off = (addr - 0xFF47) as usize;
        let old = io[0x47 + off];
        io[0x47 + off] = value;
        if old != value
            && !self.cgb_hw
            && (self.mode == 3 || self.pixel_overflow)
            && self.rendered_x > 0
        {
            let x = self.rendered_x - 1;
            if x >= 0
                && x < SCREEN_W as i32
                && self.pixel_output_time(x as u32) == self.render_time
                && self.ly < SCREEN_H as u8
            {
                let p = self.row[x as usize];
                let use_reg = if p.is_obj { 1 + (p.pal & 1) } else { 0 };
                if usize::from(use_reg) == off {
                    let pal = old | value;
                    let shade = (pal >> (p.color * 2)) & 3;
                    let pal_idx = if p.is_obj { 8 + (p.pal & 1) } else { 0 };
                    let rgb = self.palette_rgb(pal_idx, shade);
                    let idx = self.ly as usize * SCREEN_W + x as usize;
                    self.frame_buffer[idx] = shade;
                    self.rgb_buffer[idx * 3..idx * 3 + 3].copy_from_slice(&rgb);
                }
            }
        }
    }

    /// Decode a palette RAM entry into RGB888. `pal_idx` is 0–7 for the BG
    /// palettes or 8–15 for the OBJ palettes; `col` is the 2-bit colour index.
    fn palette_rgb(&self, pal_idx: u8, col: u8) -> [u8; 3] {
        let (ram, p) = if pal_idx >= 8 {
            (self.obj_pal, pal_idx - 8)
        } else {
            (self.bg_pal, pal_idx)
        };
        let i = (p as usize & 7) * 8 + (col as usize & 3) * 2;
        let lo = ram[i];
        let hi = ram[i + 1];
        let c15 = (hi as u16 & 0x7F) << 8 | lo as u16;
        let expand = |x: u16| ((x << 3) | (x >> 2)) as u8;
        [
            expand(c15 & 0x1F),
            expand((c15 >> 5) & 0x1F),
            expand((c15 >> 10) & 0x1F),
        ]
    }

    /// OAM reads are inaccessible from the internal entry into mode 2 until
    /// the delayed STAT update leaves mode 3.
    pub(crate) fn oam_locked(&self) -> bool {
        self.mode >= 2 || (self.shadow_stat & 3) >= 2
    }

    /// OAM writes become inaccessible with the delayed STAT update and open
    /// for the four dots between internal mode 3 entry and that update.
    pub(crate) fn oam_write_locked(&self) -> bool {
        let stat_mode = self.shadow_stat & 3;
        stat_mode == 3 || (stat_mode == 2 && self.mode == 2)
    }

    /// VRAM reads are inaccessible from internal mode 3 entry until the
    /// delayed STAT update reports mode 0/1/2.
    pub(crate) fn vram_locked(&self) -> bool {
        self.mode == 3 || (self.shadow_stat & 3) == 3
    }

    /// VRAM writes are blocked only while STAT itself reports mode 3.
    pub(crate) fn vram_write_locked(&self) -> bool {
        (self.shadow_stat & 3) == 3
    }

    fn reset_window_frame(&mut self) {
        self.win_wy_triggered = false;
        self.win_wx_triggered = false;
        self.win_current_wy = 0;
        self.win_current_wx = 0;
        self.last_y = SCREEN_H as i32;
        self.last_x = 0;
    }

    fn write_stat(&mut self, io: &mut [u8; 0x80], stat: u8) {
        io[0x41] = stat;
        self.shadow_stat = stat;
    }

    fn clear_lyc(&mut self, io: &mut [u8; 0x80]) {
        let old = io[0x41];
        self.write_stat(io, old & !0x04);
    }

    fn schedule_stat_mode(&mut self, mode: u8) {
        self.pending_stat_mode = mode & 3;
        self.stat_delay = 4;
    }

    fn apply_pending_stat(&mut self, io: &mut [u8; 0x80]) {
        let mode = self.pending_stat_mode;
        if mode == 0xFF {
            return;
        }
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        let old = io[0x41];
        let mut new = (old & !0x03) | (mode & 3);
        if io[0x44] == io[0x45] {
            new |= 0x04;
        } else {
            new &= !0x04;
        }
        self.raise_stat_irq_if_rising(io, old, new);
        self.write_stat(io, new);
    }

    fn raise_stat_irq_if_rising(&self, io: &mut [u8; 0x80], old: u8, new: u8) {
        if !stat_asserted(old) && stat_asserted(new) {
            io[0x0F] |= 0x02;
        }
    }

    /// Process CPU register writes since the last call, before advancing time.
    fn sync_regs(&mut self, io: &mut [u8; 0x80]) {
        if io[0x40] != self.shadow_lcdc {
            let old = self.shadow_lcdc;
            let new = io[0x40];
            let before = in_window(old, self.shadow_wx);
            self.shadow_lcdc = new;
            let after = in_window(new, self.shadow_wx);
            self.update_window(before, after, self.shadow_wy);
            let was_on = old & LCDC_ENABLE != 0;
            let now_on = new & LCDC_ENABLE != 0;
            if !was_on && now_on {
                self.lcd_on(io);
            } else if was_on && !now_on {
                self.lcd_off(io);
            }
        }

        if io[0x41] != self.shadow_stat {
            let old = self.shadow_stat;
            let value = io[0x41];
            let new = (old & 0x07) | (value & 0x78);
            if io[0x40] & LCDC_ENABLE != 0
                && !self.cgb
                && !stat_asserted(old)
                && (self.mode < 2 || new & 0x04 != 0)
            {
                io[0x0F] |= 0x02;
            }
            self.write_stat(io, new);
        }

        if io[0x45] != self.shadow_lyc {
            let value = io[0x45];
            self.shadow_lyc = value;
            let old = io[0x41];
            let mut stat = old;
            if io[0x40] & LCDC_ENABLE != 0 {
                if value == self.ly {
                    stat |= 0x04;
                } else {
                    stat &= !0x04;
                }
                self.raise_stat_irq_if_rising(io, old, stat);
            }
            self.write_stat(io, stat);
        }

        if io[0x4A] != self.shadow_wy {
            let old_wy = self.shadow_wy;
            let before = in_window(self.shadow_lcdc, self.shadow_wx);
            self.shadow_wy = io[0x4A];
            let after = in_window(self.shadow_lcdc, self.shadow_wx);
            self.update_window(before, after, old_wy);
        }

        if io[0x4B] != self.shadow_wx {
            let before = in_window(self.shadow_lcdc, self.shadow_wx);
            self.shadow_wx = io[0x4B];
            let after = in_window(self.shadow_lcdc, self.shadow_wx);
            self.update_window(before, after, self.shadow_wy);
        }

        if io[0x43] != self.shadow_scx {
            self.shadow_scx = io[0x43];
            // Fine X scroll is latched shortly after mode 3 begins (before the
            // first pixel is emitted for SCX=0); later low-bit writes are
            // ignored while the coarse bits still take effect.
            if self.mode == 3 && self.dot < 12 {
                self.scx_low = io[0x43] & 7;
            }
        }
    }

    fn lcd_on(&mut self, io: &mut [u8; 0x80]) {
        // Line 0 after enable reports mode 0, keeps OAM/VRAM accessible and
        // transitions directly into mode 3 at dot 76; STAT changes 4 dots
        // later.
        self.mode = 0;
        self.mode_len = MODE2_LEN;
        self.first_line = true;
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        self.dot = 0;
        self.ly = 0;
        self.rendered_x = 0;
        io[0x44] = 0;
        self.apply_stat_mode_now(io, 0);
    }

    fn apply_stat_mode_now(&mut self, io: &mut [u8; 0x80], mode: u8) {
        let old = io[0x41];
        let mut stat = (old & !0x03) | (mode & 3);
        if io[0x44] == io[0x45] {
            stat |= 0x04;
        } else {
            stat &= !0x04;
        }
        self.raise_stat_irq_if_rising(io, old, stat);
        self.write_stat(io, stat);
    }

    fn lcd_off(&mut self, io: &mut [u8; 0x80]) {
        self.mode = 0;
        self.mode_len = 0;
        self.first_line = false;
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        self.dot = 0;
        self.ly = 0;
        self.rendered_x = 0;
        io[0x44] = 0;
        let old = io[0x41];
        let stat = old & !0x03;
        self.write_stat(io, stat);
    }

    fn update_window(&mut self, before: bool, after: bool, old_wy: u8) {
        if self.last_y >= SCREEN_H as i32 || !(after || before) {
            return;
        }
        if !self.win_wy_triggered && self.last_x == SCREEN_W as i32 && self.last_y != old_wy as i32
        {
            return;
        }
        if self.last_y >= old_wy as i32 {
            if !after {
                self.win_current_wy -= self.last_y;
                self.win_wy_triggered = true;
            } else if !before {
                if !self.win_wy_triggered {
                    self.win_current_wy = self.last_y - self.shadow_wy as i32;
                    if self.last_y >= self.shadow_wy as i32 && self.last_x > self.shadow_wx as i32 {
                        self.win_current_wy += 1;
                    }
                } else {
                    self.win_current_wy += self.last_y;
                }
            } else if self.shadow_wy != old_wy {
                self.win_current_wy += old_wy as i32 - self.shadow_wy as i32;
                self.win_wy_triggered = true;
            }
        }
    }

    /// Advance the PPU by `cycles` T-cycles (already halved in double speed).
    pub fn step(
        &mut self,
        cycles: u32,
        io: &mut [u8; 0x80],
        vram: &mut [u8; 0x4000],
        oam: &mut [u8; 0xA0],
    ) {
        self.sync_regs(io);
        if io[0x40] & LCDC_ENABLE == 0 {
            return;
        }
        if self.mode == 3 || self.pixel_overflow {
            self.record_fetch_regs(io);
        }
        let mut remaining = cycles;
        while remaining > 0 {
            let mut left = self.mode_len.saturating_sub(self.dot).max(1);
            if self.pending_stat_mode != 0xFF {
                left = left.min((self.stat_delay as u32).max(1));
            }
            let chunk = remaining.min(left);
            // On CGB the line-144 mode 2 STAT interrupt is asserted one
            // M-cycle before VBlank starts.
            if self.cgb_hw
                && self.mode == 0
                && self.ly == 143
                && self.mode_len > 0
                && self.mode_len.saturating_sub(self.dot + chunk) == 4
                && io[0x41] & 0x20 != 0
            {
                io[0x0F] |= 0x02;
            }
            if self.mode == 3 {
                self.advance_mode3(chunk, io, vram, oam);
            } else {
                self.dot += chunk;
                if self.mode == 0 && self.pixel_overflow {
                    self.render_time += chunk;
                    self.emit_pixels(io, vram, oam);
                }
            }
            remaining -= chunk;
            if self.pending_stat_mode != 0xFF {
                let d = (self.stat_delay as u32).saturating_sub(chunk);
                if d == 0 {
                    self.apply_pending_stat(io);
                } else {
                    self.stat_delay = d as u8;
                }
            }
            if self.mode_len > 0 && self.dot >= self.mode_len {
                self.finish_mode(io, vram, oam);
            }
        }
    }

    fn finish_mode(&mut self, io: &mut [u8; 0x80], vram: &mut [u8; 0x4000], oam: &mut [u8; 0xA0]) {
        match self.mode {
            0 => {
                if self.first_line {
                    self.begin_mode3(io, oam);
                    self.apply_stat_mode_now(io, 3);
                } else {
                    self.end_mode0(io);
                }
            }
            1 => self.end_mode1(io),
            2 => self.end_mode2(io, oam),
            3 => self.end_mode3(io, vram, oam),
            _ => {}
        }
    }

    fn end_mode0(&mut self, io: &mut [u8; 0x80]) {
        // finishScanline: HBlank ends, horizontal window offset resets.
        self.pixel_overflow = false;
        self.last_x = 0;
        self.win_current_wx = 0;

        self.ly = self.ly.wrapping_add(1);
        io[0x44] = self.ly;
        self.dot = 0;
        let old = io[0x41];

        if self.ly < SCREEN_H as u8 {
            self.mode = 2;
            self.mode2_len = MODE2_LEN;
            self.mode_len = MODE2_LEN;
        } else {
            self.mode = 1;
            self.mode_len = LINE_LEN;
            if self.ly == SCREEN_H as u8 {
                self.reset_window_frame();
                io[0x0F] |= 0x01;
                self.vblank_interrupts += 1;
                // DMG OAM-IRQ line quirk at the mode 0->1 transition.
                if !self.cgb_hw && !stat_asserted(old) && old & 0x20 != 0 {
                    io[0x0F] |= 0x02;
                }
            }
        }
        self.clear_lyc(io);
        self.schedule_stat_mode(self.mode);
    }

    fn end_mode1(&mut self, io: &mut [u8; 0x80]) {
        if io[0x40] & LCDC_ENABLE == 0 {
            return;
        }
        self.ly = self.ly.wrapping_add(1);
        self.dot = 0;
        let next = if self.ly == 155 {
            self.ly = 0;
            io[0x44] = 0;
            self.mode = 2;
            // Line 0's mode 2 is four dots shorter than normal lines.
            self.mode2_len = MODE2_LEN - 4;
            self.mode2_len
        } else if self.ly == 154 {
            io[0x44] = 0;
            BOOT_LINE154_LY0_LEN
        } else if self.ly == 153 {
            io[0x44] = self.ly;
            BOOT_LINE153_LEN
        } else {
            io[0x44] = self.ly;
            LINE_LEN
        };
        self.mode_len = next;
        self.clear_lyc(io);
        self.schedule_stat_mode(self.mode);
    }

    fn end_mode2(&mut self, io: &mut [u8; 0x80], oam: &[u8; 0xA0]) {
        self.begin_mode3(io, oam);
        self.schedule_stat_mode(3);
    }

    /// Compute the per-sprite mode 3 fetch penalties. A sprite's alignment
    /// wait depends on the background tile containing its leftmost pixel and
    /// is only paid once per tile; every sprite also pays a flat 6-dot fetch.
    fn compute_sprite_penalties(&mut self, io: &[u8; 0x80]) {
        let scx = io[0x43] as i32;
        let mut last_tile: Option<i32> = None;
        for i in 0..self.line_sprite_count {
            let raw_x = self.line_sprites[i].x as i32;
            self.line_sprite_penalty[i] = 0;
            if raw_x >= 168 {
                continue;
            }
            let pixel_x = raw_x - 8;
            let tile = (pixel_x + scx).div_euclid(8) & 31;
            let align = if last_tile == Some(tile) {
                0
            } else if raw_x == 0 {
                5
            } else {
                let col = (pixel_x + scx).rem_euclid(8);
                (5 - col).max(0) as u32
            };
            last_tile = Some(tile);
            self.line_sprite_penalty[i] = SPRITE_FETCH_COST + align;
        }
    }

    fn begin_mode3(&mut self, io: &[u8; 0x80], oam: &[u8; 0xA0]) {
        self.scan_oam(io[0x40], oam);
        self.scx_low = io[0x43] & 7;
        let scx_low = self.scx_low as i32;
        self.mode = 3;
        self.mode3_x0 = -scx_low;
        self.compute_sprite_penalties(io);
        let penalty_total: u32 = self.line_sprite_penalty[..self.line_sprite_count]
            .iter()
            .sum();
        let sprite_overlap = if penalty_total > 0 { 3 } else { 0 };
        self.mode_len = MODE3_BASE + scx_low as u32 + penalty_total - sprite_overlap;
        self.dot = 0;
        self.render_time = 0;
        self.pixel_overflow = false;
        self.rendered_x = 0;
        self.fetch_hist.clear();
        self.fetch_hist.push((0, Self::fetch_regs(io)));
    }

    fn end_mode3(&mut self, io: &mut [u8; 0x80], vram: &mut [u8; 0x4000], oam: &mut [u8; 0xA0]) {
        let _ = (vram, oam);
        let mode3_len = self.mode_len;
        // Pixels are emitted by the pipeline's own clock and may trail the
        // mode 3 boundary by a few dots; keep rendering into the start of
        // mode 0 until the last pixel is out.
        self.pixel_overflow = self.rendered_x < SCREEN_W as i32;
        self.mode = 0;
        self.dot = 0;
        // Mode 0 fills exactly the rest of the 456-dot scanline.
        let mode0 = LINE_LEN - self.mode2_len - mode3_len;
        if self.first_line {
            // The first line after LCD enable is 4 dots shorter and updates
            // STAT immediately; normal 4-dot STAT lag starts with line 1.
            self.first_line = false;
            self.mode_len = mode0 - 4;
            self.apply_stat_mode_now(io, 0);
        } else {
            self.mode_len = mode0;
            self.schedule_stat_mode(0);
        }
    }

    /// T-cycles from mode 3 start until display pixel `x` is emitted. The
    /// pixel pipeline takes 12 dots (+ fine scroll) before the first pixel,
    /// and each selected sprite pauses the stream by 6-11 dots when the
    /// fetcher reaches its left edge.
    fn pixel_output_time(&self, x: u32) -> u32 {
        let mut t = 19 + self.scx_low as u32 + x;
        for i in 0..self.line_sprite_count {
            let sx = self.line_sprites[i].x as i32;
            if sx >= 168 {
                continue;
            }
            let trigger = (sx - 8).max(0) as u32;
            if trigger <= x {
                t += self.line_sprite_penalty[i];
            }
        }
        t
    }

    fn advance_mode3(
        &mut self,
        chunk: u32,
        io: &[u8; 0x80],
        vram: &[u8; 0x4000],
        oam: &[u8; 0xA0],
    ) {
        self.dot += chunk;
        self.render_time += chunk;
        self.emit_pixels(io, vram, oam);
    }

    fn emit_pixels(&mut self, io: &[u8; 0x80], vram: &[u8; 0x4000], oam: &[u8; 0xA0]) {
        let old = self.rendered_x;
        while self.rendered_x < SCREEN_W as i32
            && self.pixel_output_time(self.rendered_x as u32) <= self.render_time
        {
            self.rendered_x += 1;
        }
        if self.rendered_x != old {
            self.draw_range(old, self.rendered_x, io, vram, oam);
        }
        if self.rendered_x >= SCREEN_W as i32 {
            self.pixel_overflow = false;
        }
    }

    fn scan_oam(&mut self, lcdc: u8, oam: &[u8; 0xA0]) {
        let height: u8 = if lcdc & LCDC_OBJ_SIZE != 0 { 16 } else { 8 };
        let y = self.ly as i32;
        let mut found: [(i32, u8, u8, u8, u8); 10] = [(0, 0, 0, 0, 0); 10];
        let mut count = 0usize;
        for i in 0..40 {
            let o = i * 4;
            let oy = oam[o] as i32;
            if y < oy - 16 || y >= oy - 16 + height as i32 {
                continue;
            }
            found[count] = (i as i32, oam[o], oam[o + 1], oam[o + 2], oam[o + 3]);
            count += 1;
            if count == 10 {
                break;
            }
        }
        if !self.cgb {
            // DMG: lower X wins, ties go to the earlier OAM entry.
            found[..count].sort_by_key(|t| (t.2 as i32, t.0));
        }
        for (slot, &(_, y, x, tile, attr)) in found[..count].iter().enumerate() {
            self.line_sprites[slot] = Sprite {
                x: x as i16,
                y,
                tile,
                attr,
                height,
            };
        }
        self.line_sprite_count = count;
    }

    fn draw_range(
        &mut self,
        start: i32,
        end: i32,
        io: &[u8; 0x80],
        vram: &[u8; 0x4000],
        oam: &[u8; 0xA0],
    ) {
        let y = self.ly as i32;
        self.last_y = y;
        self.last_x = end;
        if start >= end || self.ly >= SCREEN_H as u8 {
            return;
        }
        let start = start.max(0) as usize;
        let end = end.min(SCREEN_W as i32) as usize;
        if start >= end {
            return;
        }
        self.row[start..end].fill(RowPixel::default());

        let lcdc = io[0x40];
        // SCX bits 0-2 are latched at the start of mode 3; writes during mode
        // 3 only change the coarse (tile map) scroll bits.
        let scx = ((io[0x43] & 0xF8) | self.scx_low) as i32;
        let scy = io[0x42] as i32;
        let bg_win_enabled = lcdc & LCDC_BG_ENABLE != 0 || self.cgb;

        if bg_win_enabled {
            let reg_wy = io[0x4A] as i32;
            let reg_wx = io[0x4B] as i32;
            let mut wy = reg_wy + self.win_current_wy;
            let wx = reg_wx + self.win_current_wx - 7;
            if lcdc & LCDC_WIN_ENABLE != 0 {
                if wy == y {
                    self.win_wy_triggered = true;
                }
                if !self.win_wx_triggered && self.win_wy_triggered && wx < end as i32 {
                    self.win_current_wy += y - wy;
                    wy += y - wy;
                    self.win_wx_triggered = true;
                }
            }
            let win_active =
                lcdc & LCDC_WIN_ENABLE != 0 && self.win_wx_triggered && wx < end as i32;
            if win_active {
                if wx > start as i32 {
                    let bg_end = (wx as usize).min(end);
                    self.draw_background(start, bg_end, scx, scy + y, false, io, vram);
                }
                let win_start = wx.max(start as i32).max(0) as usize;
                if win_start < end {
                    self.draw_background(win_start, end, -wx, y - wy, true, io, vram);
                }
            } else {
                self.draw_background(start, end, scx, scy + y, false, io, vram);
            }
        }

        if lcdc & LCDC_OBJ_ENABLE != 0 {
            self.draw_sprites(start, end, y, io, vram);
        }
        self.output_span(start, end, io);
        let _ = oam;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_background(
        &mut self,
        start: usize,
        end: usize,
        sx: i32,
        sy: i32,
        is_window: bool,
        io: &[u8; 0x80],
        vram: &[u8; 0x4000],
    ) {
        if start >= end {
            return;
        }
        if is_window {
            self.draw_window_legacy(start, end, sx, sy, io, vram);
            return;
        }
        let scx_low = self.scx_low as i32;
        let y = self.ly as i32;
        let cgb = self.cgb;
        let current_lcdc = io[0x40];
        let mut pauses: [(u32, u32); 10] = [(0, 0); 10];
        for (i, slot) in pauses.iter_mut().enumerate().take(self.line_sprite_count) {
            let raw_x = self.line_sprites[i].x as i32;
            if raw_x < 168 {
                let trigger = (11 + scx_low + raw_x).max(0) as u32;
                *slot = (trigger, self.line_sprite_penalty[i]);
            }
        }
        for x in start..end {
            let j = x as i32 + scx_low;
            let k = j.div_euclid(8);
            let col = j.rem_euclid(8) as u32;
            let nominal = 11 + 8 * k as u32;
            let mut pause = 0u32;
            for &(trigger, penalty) in pauses.iter().take(self.line_sprite_count) {
                if trigger < nominal {
                    pause += penalty;
                }
            }
            let f = nominal + pause;
            // CGB hardware samples the fetcher stages two dots ahead of DMG.
            let shift = if self.cgb_hw { 2 } else { 0 };
            let f = f.saturating_sub(shift);
            let r_map = self.regs_at(f, io);
            let r_low = self.regs_at(f + 2, io);
            let r_high = self.regs_at(f + 4, io);

            let map_base = if r_map.lcdc & LCDC_BG_MAP != 0 {
                0x1C00
            } else {
                0x1800
            };
            let top_x = (((r_map.scx >> 3) as i32 + k) & 0x1F) as usize;
            let top_y = (((y + r_map.scy as i32) >> 3) & 0x1F) as usize;
            let map_idx = map_base + top_y * 32 + top_x;
            let tile_num = vram[map_idx];
            let attr = if cgb { vram[0x2000 + map_idx] } else { 0 };
            let mut pal = 0u8;
            let mut bg_prio = false;
            let mut bank = 0usize;
            let mut vflip = false;
            let mut hflip = false;
            if cgb {
                pal = attr & 7;
                if attr & 0x80 != 0 && current_lcdc & LCDC_BG_ENABLE != 0 {
                    bg_prio = true;
                }
                if attr & 0x08 != 0 {
                    bank = 0x2000;
                }
                vflip = attr & 0x40 != 0;
                hflip = attr & 0x20 != 0;
            }
            let bit = if hflip { col } else { 7 - col };
            let row_base = y + r_low.scy as i32;
            let row_low = if vflip {
                7 - (row_base & 7)
            } else {
                row_base & 7
            } as usize;
            let tile_addr_low = if r_low.lcdc & LCDC_TILE_DATA != 0 {
                bank + tile_num as usize * 16
            } else {
                bank + (0x1000i32 + (tile_num as i8 as i32) * 16) as usize
            };
            let addr_low = tile_addr_low + row_low * 2;
            let lo = vram[addr_low];
            let row_high_base = y + r_high.scy as i32;
            let row_high = if vflip {
                7 - (row_high_base & 7)
            } else {
                row_high_base & 7
            } as usize;
            let tile_addr_high = if r_high.lcdc & LCDC_TILE_DATA != 0 {
                bank + tile_num as usize * 16
            } else {
                bank + (0x1000i32 + (tile_num as i8 as i32) * 16) as usize
            };
            let hi = vram[tile_addr_high + row_high * 2 + 1];
            let color = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
            self.row[x] = RowPixel {
                color,
                pal,
                is_obj: false,
                bg_prio,
            };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_window_legacy(
        &mut self,
        start: usize,
        end: usize,
        sx: i32,
        sy: i32,
        io: &[u8; 0x80],
        vram: &[u8; 0x4000],
    ) {
        let lcdc = io[0x40];
        let map_base = if lcdc & LCDC_WIN_MAP != 0 {
            0x1C00
        } else {
            0x1800
        };
        let top_y = ((sy >> 3) & 0x1F) as usize;
        let bottom_y = (sy & 7) as usize;
        for x in start..end {
            let sx_pos = x as i32 + sx;
            let top_x = ((sx_pos >> 3) & 0x1F) as usize;
            let mut bottom_x = 7 - (sx_pos & 7) as usize;
            let map_idx = map_base + top_y * 32 + top_x;
            let tile_num = vram[map_idx];
            let attr = if self.cgb { vram[0x2000 + map_idx] } else { 0 };
            let mut pal = 0u8;
            let mut bg_prio = false;
            let mut bank = 0usize;
            let mut local_y = bottom_y;
            if self.cgb {
                pal = attr & 7;
                if attr & 0x80 != 0 && lcdc & LCDC_BG_ENABLE != 0 {
                    bg_prio = true;
                }
                if attr & 0x08 != 0 {
                    bank = 0x2000;
                }
                if attr & 0x40 != 0 {
                    local_y = 7 - bottom_y;
                }
                if attr & 0x20 != 0 {
                    bottom_x = 7 - bottom_x;
                }
            }
            let tile_addr = if lcdc & LCDC_TILE_DATA != 0 {
                bank + tile_num as usize * 16
            } else {
                bank + (0x1000i32 + (tile_num as i8 as i32) * 16) as usize
            };
            let addr = tile_addr + local_y * 2;
            let lo = vram[addr];
            let hi = vram[addr + 1];
            let color = ((hi >> bottom_x) & 1) << 1 | ((lo >> bottom_x) & 1);
            self.row[x] = RowPixel {
                color,
                pal,
                is_obj: false,
                bg_prio,
            };
        }
    }

    fn draw_sprites(
        &mut self,
        start: usize,
        end: usize,
        y: i32,
        io: &[u8; 0x80],
        vram: &[u8; 0x4000],
    ) {
        let lcdc = io[0x40];
        let cgb = self.cgb;
        let bg_enabled = lcdc & LCDC_BG_ENABLE != 0;
        let tall = lcdc & LCDC_OBJ_SIZE != 0;
        for idx in 0..self.line_sprite_count {
            let s = self.line_sprites[idx];
            let obj_x = s.x as i32;
            let ix = obj_x - 8;
            if end as i32 <= ix || start as i32 >= ix + 8 {
                continue;
            }
            let row_start = (start as i32).max(ix).max(0) as usize;
            let row_end = (end as i32).min(ix + 8).max(0) as usize;
            if row_start >= row_end {
                continue;
            }
            let obj_y = s.y as i32;
            let vflip = s.attr & 0x40 != 0;
            let hflip = s.attr & 0x20 != 0;
            let mut tile_offset = 0i32;
            let bottom_y = if vflip {
                if tall && y - obj_y < -8 {
                    tile_offset += 1;
                }
                7 - ((y - obj_y - 16) & 7)
            } else {
                if tall && y - obj_y >= -8 {
                    tile_offset += 1;
                }
                (y - obj_y - 16) & 7
            };
            if tall && s.tile & 1 != 0 {
                tile_offset -= 1;
            }
            let obj_tile = (s.tile as i32 + tile_offset) as usize;
            let behind = s.attr & 0x80 != 0;
            let (pal, bank) = if cgb {
                (s.attr & 7, if s.attr & 0x08 != 0 { 0x2000 } else { 0 })
            } else {
                (if s.attr & 0x10 != 0 { 1 } else { 0 }, 0)
            };
            let row_addr = bank + obj_tile * 16 + bottom_y as usize * 2;
            let lo = vram[row_addr & 0x3FFF];
            let hi = vram[(row_addr + 1) & 0x3FFF];
            let eff_behind = behind && !(cgb && !bg_enabled);
            for x in row_start..row_end {
                let dx = x as i32 - obj_x;
                let bit = if hflip {
                    (dx & 7) as usize
                } else {
                    7 - (dx & 7) as usize
                };
                let color = ((hi >> bit) & 1) << 1 | ((lo >> bit) & 1);
                if color == 0 {
                    continue;
                }
                let cur = &mut self.row[x];
                if cur.is_obj {
                    continue;
                }
                if eff_behind && cur.color != 0 {
                    continue;
                }
                if !eff_behind && cur.bg_prio && cur.color != 0 {
                    continue;
                }
                *cur = RowPixel {
                    color,
                    pal,
                    is_obj: true,
                    bg_prio: false,
                };
            }
        }
    }

    fn output_span(&mut self, start: usize, end: usize, io: &[u8; 0x80]) {
        let row_base = self.ly as usize * SCREEN_W;
        let cgb = self.cgb;
        let bgp = io[0x47];
        let obp0 = io[0x48];
        let obp1 = io[0x49];
        for x in start..end {
            let p = self.row[x];
            let (shade, rgb) = if cgb {
                let pal = if p.is_obj { 8 + (p.pal & 7) } else { p.pal & 7 };
                (p.color, self.palette_rgb(pal, p.color))
            } else {
                let shade = if p.is_obj {
                    let obp = if p.pal & 1 != 0 { obp1 } else { obp0 };
                    (obp >> (p.color * 2)) & 3
                } else {
                    (bgp >> (p.color * 2)) & 3
                };
                let pal = if p.is_obj { 8 + (p.pal & 1) } else { 0 };
                (shade, self.palette_rgb(pal, shade))
            };
            let idx = row_base + x;
            self.frame_buffer[idx] = shade;
            let o = idx * 3;
            self.rgb_buffer[o] = rgb[0];
            self.rgb_buffer[o + 1] = rgb[1];
            self.rgb_buffer[o + 2] = rgb[2];
        }
    }
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
    }
}

impl emu_core::device::Device for Ppu {
    fn kind(&self) -> &'static str {
        "PPU"
    }

    fn reset(&mut self) {
        *self = Ppu::new();
    }

    fn tick(&mut self, cycles: u32, bus: &mut dyn emu_core::bus::Bus) {
        if let Some(gb) = bus.as_any_mut().downcast_mut::<crate::bus::Bus>() {
            self.step(cycles, &mut gb.io, &mut gb.vram, &mut gb.oam);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stepping_ppu() -> ([u8; 0x80], [u8; 0x4000], [u8; 0xA0], Ppu) {
        let mut io = [0u8; 0x80];
        io[0x40] = 0x91; // LCD on, BG on, unsigned tile data
        let vram = [0u8; 0x4000];
        let oam = [0u8; 0xA0];
        let mut ppu = Ppu::new();
        ppu.boot_start(&mut io);
        (io, vram, oam, ppu)
    }

    #[test]
    fn mode_timings_follow_dot_clock() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        ppu.step(79, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 2, "still mode 2 at dot 79");
        ppu.step(5, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 3, "STAT reports mode 3 four dots later");
        ppu.step(MODE3_BASE - 4, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.mode, 0, "internal mode 0 after 252 dots");
        assert_eq!(io[0x41] & 3, 3, "STAT still reports mode 3 for 4 dots");
        ppu.step(4, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 0, "mode 0 reaches STAT");
        ppu.step(MODE0_BASE - 4, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 1, "LY advances at the internal line boundary");
        assert_eq!(io[0x44], 1);
        ppu.step(4, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 2, "mode 2 reaches STAT 4 dots later");
    }

    #[test]
    fn mode3_length_includes_scx_and_sprite_penalties() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        io[0x43] = 5; // SCX low 3 bits
        for i in 0..2 {
            oam[i * 4] = 16; // Y = 16 -> visible on line 0
            oam[i * 4 + 1] = 8 * (i as u8 + 1);
        }
        ppu.step(80, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.line_sprite_count, 2);
        // 172 + 5 (SCX) + 6 + 6 (two sprites in an already aligned tile)
        // - 3 (sprite-line fetch/STAT overlap) = 186 dots.
        assert_eq!(ppu.mode_len, 186);
        ppu.step(185, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.mode, 3);
        ppu.step(1, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.mode, 0);
        ppu.step(4, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 0);
    }

    #[test]
    fn stat_oam_interrupt_fires_on_mode_two_entry() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        io[0x41] = 0x20; // enable OAM (mode 2) STAT interrupt
        io[0x0F] = 0;
        ppu.step(460, &mut io, &mut vram, &mut oam); // line 0 -> STAT mode 2
        assert_ne!(
            io[0x0F] & 0x02,
            0,
            "OAM STAT interrupt fires entering mode 2"
        );
        assert_eq!(io[0x41] & 0x20, 0x20);
    }

    #[test]
    fn stat_oam_interrupt_does_not_fire_when_disabled() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        io[0x41] = 0x00;
        io[0x0F] = 0;
        ppu.step(460, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x0F] & 0x02, 0, "no STAT interrupt when disabled");
    }

    #[test]
    fn stat_lyc_interrupt_fires_on_coincidence_edge() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        io[0x45] = 1; // LYC = 1
        io[0x41] = 0x40; // enable LYC STAT interrupt
        io[0x0F] = 0;
        ppu.step(460, &mut io, &mut vram, &mut oam); // LY 0->1 and delayed STAT update
        assert_ne!(
            io[0x0F] & 0x02,
            0,
            "LYC STAT interrupt fires on coincidence"
        );
        assert_ne!(io[0x41] & 0x04, 0, "coincidence flag set");
    }

    #[test]
    fn cgb_sprite_with_priority_bit_is_hidden_behind_bg_colour() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        ppu.cgb = true;
        io[0x40] = 0x93; // LCD/BG/OBJ on
        ppu.bg_pal[2] = 0x1F; // BG palette 0 colour 1 = red
        ppu.bg_pal[3] = 0;
        ppu.obj_pal[2] = 0xE0; // OBJ palette 0 colour 1 = green
        ppu.obj_pal[3] = 0x03;
        // BG tile 1 is colour 1 on every pixel; the first tile row maps to it.
        vram[0x10] = 0xFF;
        for i in 0..32 {
            vram[0x1800 + i] = 1;
        }
        // Sprite at OAM X=16 (left edge screen x=8), Y=16, tile 1, priority.
        oam[0] = 16;
        oam[1] = 16;
        oam[2] = 1;
        oam[3] = 0x80;
        vram[0x10] = 0xFF;
        ppu.step(80 + MODE3_BASE, &mut io, &mut vram, &mut oam);
        let at = |x: usize| &ppu.rgb_buffer[x * 3..x * 3 + 3];
        assert_eq!(at(8), &[255, 0, 0], "priority sprite is hidden behind BG");

        // Clear the priority bit: the same sprite now shows over the BG.
        let (mut io2, mut vram2, mut oam2, mut ppu2) = stepping_ppu();
        ppu2.cgb = true;
        io2[0x40] = 0x93;
        ppu2.bg_pal[2] = 0x1F;
        ppu2.obj_pal[2] = 0xE0;
        ppu2.obj_pal[3] = 0x03;
        vram2[0x10] = 0xFF;
        for i in 0..32 {
            vram2[0x1800 + i] = 1;
        }
        oam2[0] = 16;
        oam2[1] = 16;
        oam2[2] = 1;
        oam2[3] = 0;
        vram2[0x10] = 0xFF;
        ppu2.step(80 + MODE3_BASE, &mut io2, &mut vram2, &mut oam2);
        let at2 = |x: usize| &ppu2.rgb_buffer[x * 3..x * 3 + 3];
        assert_eq!(at2(8), &[0, 255, 0], "non-priority sprite draws over BG");
    }

    #[test]
    fn lcdon_timing_matches_mooneye_expectations() {
        const COUNTS: [u32; 8] = [0, 17, 60, 110, 130, 174, 224, 244];
        const EXP_LY: [[u8; 8]; 3] = [
            [0, 0, 0, 0, 1, 1, 1, 2],
            [0, 0, 0, 1, 1, 1, 2, 2],
            [0, 0, 0, 1, 1, 1, 2, 2],
        ];
        const EXP_STAT0: [[u8; 8]; 3] = [
            [0x84, 0x84, 0x87, 0x84, 0x82, 0x83, 0x80, 0x82],
            [0x84, 0x87, 0x84, 0x80, 0x82, 0x80, 0x80, 0x82],
            [0x84, 0x87, 0x84, 0x82, 0x83, 0x80, 0x82, 0x83],
        ];
        const EXP_STAT1: [[u8; 8]; 3] = [
            [0x80, 0x80, 0x83, 0x80, 0x86, 0x87, 0x84, 0x82],
            [0x80, 0x83, 0x80, 0x80, 0x86, 0x84, 0x80, 0x82],
            [0x80, 0x83, 0x80, 0x86, 0x87, 0x84, 0x82, 0x83],
        ];
        for lyc in [0u8, 1u8] {
            let mut io = [0u8; 0x80];
            let mut vram = [0u8; 0x4000];
            let mut oam = [0u8; 0xA0];
            let mut ppu = Ppu::new();
            ppu.step(0, &mut io, &mut vram, &mut oam);
            for pass in 0..3 {
                io[0x45] = lyc;
                io[0x40] = 0x81;
                let mut t = 0u32;
                for (i, &count) in COUNTS.iter().enumerate() {
                    let target = 8 + pass as u32 * 4 + count * 4;
                    ppu.step(target - t, &mut io, &mut vram, &mut oam);
                    t = target;
                    let ly = io[0x44];
                    let stat = io[0x41] | 0x80;
                    let exp_stat = if lyc == 0 {
                        EXP_STAT0[pass][i]
                    } else {
                        EXP_STAT1[pass][i]
                    };
                    assert_eq!(ly, EXP_LY[pass][i], "LY at pass {pass} sample {i}");
                    assert_eq!(stat, exp_stat, "STAT at pass {pass} sample {i}");
                }
                // disable LCD for next pass
                io[0x40] = 0;
                ppu.step(4, &mut io, &mut vram, &mut oam);
            }
        }
    }

    #[test]
    fn line_153_is_short_and_line_154_reads_zero() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        // Run 144 complete visible lines to enter mode 1 at LY=144.
        for _ in 0..SCREEN_H {
            ppu.step(LINE_LEN, &mut io, &mut vram, &mut oam);
        }
        assert_eq!(ppu.ly, 144);
        assert_eq!(io[0x44], 144);
        // Wait until the internal line is 153 (after 9 more full lines).
        for _ in 0..9 {
            ppu.step(LINE_LEN, &mut io, &mut vram, &mut oam);
        }
        assert_eq!(ppu.ly, 153);
        assert_eq!(io[0x44], 153);
        ppu.step(8, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 154);
        assert_eq!(io[0x44], 0, "LY reads 0 during the final VBlank line");
        ppu.step(448, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 0, "next frame line 0");
        ppu.step(4, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 2, "STAT mode 2 after the 4-dot delay");
    }
}

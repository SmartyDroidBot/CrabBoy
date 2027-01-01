//! Game Boy PPU: dot-timed mode machine with a dot-driven pixel FIFO.
//!
//! The mode machine (modes 2/3/0, VBlank, line 153/154 quirks and the delayed
//! STAT updates) drives the timing, while the pixel pipeline is a port of
//! SameBoy's `Core/display.c` renderer: a background/window fetcher, an
//! 8-entry background FIFO and an 8-entry object FIFO, both fed and mixed one
//! pixel per dot. Mid-scanline register writes are therefore sampled at the
//! dots where the real fetcher reads them, and mode 3 ends when the 160th
//! pixel leaves the FIFO.
//!
//! Timeline within a visible line (dots from the line boundary):
//! mode 2 occupies dots 0-80 internally (STAT reports mode 2 from dot 4),
//! mode 3 starts internally at dot 80 (STAT reports mode 3 from dot 84), the
//! FIFO engine ticks from local dot 9 of mode 3 (line dot 89), and mode 0
//! begins on the dot the last pixel is emitted.

pub const SCREEN_W: usize = 160;
pub const SCREEN_H: usize = 144;

const LINE_LEN: u32 = 456;
const MODE2_LEN: u32 = 80;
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

/// Dots into mode 3 before the FIFO engine takes its first step. The engine
/// runs three dots behind the CPU/STAT line clock so register writes see the
/// same pixel/fetch timing as the hardware tests expect.
const ENGINE_START_DOT: u32 = 11;

const FIFO_LEN: usize = 8;

/// Fetcher states: tile index (2 dots), tile data low (2), tile data high (2),
/// then the push state, which retries until the background FIFO is empty.
const FETCH_GET_TILE_T1: u8 = 0;
const FETCH_GET_TILE_T2: u8 = 1;
const FETCH_GET_TILE_DATA_LOWER_T1: u8 = 2;
const FETCH_GET_TILE_DATA_LOWER_T2: u8 = 3;
const FETCH_GET_TILE_DATA_HIGH_T1: u8 = 4;
const FETCH_GET_TILE_DATA_HIGH_T2: u8 = 5;
const FETCH_PUSH: u8 = 6;

/// `position_in_line` value while the FIFO engine is idle between lines.
const POSITION_IDLE: u8 = (-16i8) as u8;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct FifoItem {
    pub(crate) pixel: u8,
    pub(crate) palette: u8,
    pub(crate) priority: u8,
    pub(crate) bg_priority: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fifo {
    pub(crate) items: [FifoItem; FIFO_LEN],
    pub(crate) read_end: u8,
    pub(crate) size: u8,
}

impl Default for Fifo {
    fn default() -> Self {
        Fifo {
            items: [FifoItem::default(); FIFO_LEN],
            read_end: 0,
            size: 0,
        }
    }
}

impl Fifo {
    fn clear(&mut self) {
        self.read_end = 0;
        self.size = 0;
    }

    fn pop(&mut self) -> FifoItem {
        debug_assert!(self.size > 0);
        let item = self.items[(self.read_end as usize) & (FIFO_LEN - 1)];
        self.read_end = self.read_end.wrapping_add(1) & (FIFO_LEN as u8 - 1);
        self.size -= 1;
        item
    }

    /// Push one background/window tile row (always 8 pixels).
    fn push_bg_row(
        &mut self,
        mut lower: u8,
        mut upper: u8,
        palette: u8,
        bg_priority: bool,
        flip_x: bool,
    ) {
        self.size = FIFO_LEN as u8;
        if !flip_x {
            for i in 0..FIFO_LEN {
                let pixel = (lower >> 7) | ((upper >> 7) << 1);
                self.items[(self.read_end as usize + i) & (FIFO_LEN - 1)] = FifoItem {
                    pixel,
                    palette,
                    priority: 0,
                    bg_priority,
                };
                lower <<= 1;
                upper <<= 1;
            }
        } else {
            for i in 0..FIFO_LEN {
                let pixel = (lower & 1) | ((upper & 1) << 1);
                self.items[(self.read_end as usize + i) & (FIFO_LEN - 1)] = FifoItem {
                    pixel,
                    palette,
                    priority: 0,
                    bg_priority,
                };
                lower >>= 1;
                upper >>= 1;
            }
        }
    }

    /// Overlay an 8-pixel object row onto the OAM FIFO, merging with any
    /// object already there by priority (smaller `priority` wins).
    #[allow(clippy::too_many_arguments)]
    fn overlay_object_row(
        &mut self,
        lower: u8,
        upper: u8,
        palette: u8,
        bg_priority: bool,
        priority: u8,
        flip_x: bool,
    ) {
        while self.size < FIFO_LEN as u8 {
            let slot = (self.read_end as usize + self.size as usize) & (FIFO_LEN - 1);
            self.items[slot] = FifoItem::default();
            self.size += 1;
        }
        let flip_xor = if flip_x { 0u8 } else { 7u8 };
        let mut lo = lower;
        let mut hi = upper;
        for i in (0..FIFO_LEN as u8).rev() {
            let pixel = (lo >> 7) | ((hi >> 7) << 1);
            let idx = (self.read_end.wrapping_add(i ^ flip_xor) as usize) & (FIFO_LEN - 1);
            let target = &mut self.items[idx];
            if pixel != 0 && (target.pixel == 0 || target.priority > priority) {
                target.pixel = pixel;
                target.palette = palette;
                target.bg_priority = bg_priority;
                target.priority = priority;
            }
            lo <<= 1;
            hi <<= 1;
        }
    }
}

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

/// Screen X at which a pending object at `objects_x` should be fetched, as a
/// function of the current `position_in_line` (SameBoy's x_for_object_match).
#[inline]
fn x_for_object_match(position: u8) -> u8 {
    let ret = position.wrapping_add(8);
    if ret > POSITION_IDLE {
        0
    } else {
        ret
    }
}

/// A recently painted pixel, kept so a late palette write on CGB hardware
/// can repaint the last couple of dots it logically precedes.
#[derive(Clone, Copy, Default)]
pub(crate) struct RecentPixel {
    pub(crate) line_dot: u32,
    pub(crate) x: u8,
    pub(crate) ly: u8,
    pub(crate) valid: bool,
    pub(crate) is_obj: bool,
    pub(crate) color: u8,
    pub(crate) palette: u8,
}

/// Engine phase: the top of the per-dot rendering loop, or one of the sleep
/// points of an object fetch.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum EnginePhase {
    #[default]
    Main,
    ObjPre,
    ObjA,
    ObjB,
    ObjC,
    ObjD,
}

impl EnginePhase {
    pub(crate) fn to_u8(self) -> u8 {
        match self {
            EnginePhase::Main => 0,
            EnginePhase::ObjPre => 1,
            EnginePhase::ObjA => 2,
            EnginePhase::ObjB => 3,
            EnginePhase::ObjC => 4,
            EnginePhase::ObjD => 5,
        }
    }

    pub(crate) fn from_u8(v: u8) -> EnginePhase {
        match v {
            1 => EnginePhase::ObjPre,
            2 => EnginePhase::ObjA,
            3 => EnginePhase::ObjB,
            4 => EnginePhase::ObjC,
            5 => EnginePhase::ObjD,
            _ => EnginePhase::Main,
        }
    }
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
    // Shadow copies of registers to detect CPU writes at step boundaries.
    pub(crate) shadow_lcdc: u8,
    pub(crate) shadow_stat: u8,
    pub(crate) shadow_lyc: u8,
    pub(crate) shadow_wy: u8,
    pub(crate) shadow_wx: u8,
    /// Internal mode/LY transitions update the STAT mode bits and the LYC
    /// coincidence flag 4 T-cycles later. 0xFF means no update pending.
    pub(crate) pending_stat_mode: u8,
    pub(crate) stat_delay: u8,
    /// Mode 2 duration for the current line (76 on line 0 after VBlank).
    pub(crate) mode2_len: u32,
    /// Dots elapsed since the start of the current line (all modes).
    pub(crate) line_dot: u32,
    /// Line dot at which mode 3 ends and STAT reports mode 0. The last pixels
    /// of the line may still drain from the FIFO after this point.
    pub(crate) mode3_end_line_dot: u32,
    /// Previous LCDC value and the line dot of the chunk where it changed.
    /// DMG hardware applies LCDC writes one dot later than the chunk boundary.
    pub(crate) prev_lcdc: u8,
    pub(crate) lcdc_change_dot: u32,
    /// True while the last pixels of a line are draining in mode 0.
    pub(crate) engine_tail: bool,
    /// Right after LCD enable, line 0 runs in mode 0 and jumps straight to
    /// mode 3, skipping mode 2, with STAT updated without the usual 4-dot lag.
    pub(crate) first_line: bool,

    // --- Mode 3 FIFO engine (ported from SameBoy's display.c) ---
    pub(crate) bg_fifo: Fifo,
    pub(crate) oam_fifo: Fifo,
    /// Pixel coordinate in the line, SameBoy-style: starts at -16, scrolls
    /// through the discarded range, then 0..159 for the visible pixels.
    pub(crate) position_in_line: u8,
    pub(crate) window_y: u8,
    pub(crate) window_tile_x: u8,
    pub(crate) fetcher_y: u8,
    pub(crate) current_tile: u8,
    pub(crate) current_tile_attributes: u8,
    pub(crate) current_tile_data: [u8; 2],
    pub(crate) fetcher_state: u8,
    pub(crate) last_tileset: bool,
    pub(crate) last_tile_index_address: u16,
    pub(crate) last_tile_data_address: u16,
    pub(crate) data_for_sel_glitch: u8,
    /// CGB window glitch flags and DMG window-start/insert glitches.
    pub(crate) cgb_wx_glitch: bool,
    pub(crate) window_is_being_fetched: bool,
    pub(crate) line_has_fractional_scrolling: bool,
    pub(crate) insert_bg_pixel: bool,
    pub(crate) disable_window_pixel_insertion_glitch: bool,
    pub(crate) wx_triggered: bool,
    pub(crate) wy_triggered: bool,
    pub(crate) wy_just_checked: bool,
    pub(crate) wx_just_changed: bool,
    pub(crate) wx_166_interrupt_glitch: bool,
    /// Number of engine ticks for which a CGB LCDC.4 change glitches the
    /// fetcher's tile-data read.
    pub(crate) tile_sel_glitch_ticks: u8,
    /// Screen column of the next pixel to output.
    pub(crate) lcd_x: u8,
    /// Objects selected during mode 2, kept sorted descending by X (ties:
    /// the earlier OAM entry is last, so it is fetched and drawn first).
    pub(crate) visible_objs: [u8; 10],
    pub(crate) objects_x: [u8; 10],
    pub(crate) objects_y: [u8; 10],
    pub(crate) n_visible_objs: u8,
    pub(crate) orig_n_visible_objs: u8,
    pub(crate) mode2_y_bus: u8,
    pub(crate) object_flags: u8,
    pub(crate) object_tile_data: [u8; 2],
    pub(crate) object_low_line_address: u16,
    pub(crate) during_object_fetch: bool,
    pub(crate) object_fetch_aborted: bool,
    pub(crate) engine_phase: EnginePhase,
    /// Remaining skipped dots before the next engine action (sleep > 1 dots).
    pub(crate) engine_wait: u8,
    /// Recently painted pixels, used to repaint the last dots when a CGB
    /// hardware palette register write lands with access-conflict latency.
    pub(crate) recent: [RecentPixel; 3],
    /// Number of valid entries in `recent` (oldest first).
    pub(crate) recent_count: u8,
    // DMG palette write conflict: a write landing on the dot a pixel leaves the
    // FIFO makes that pixel use the OR of the old and new register values.
    pub(crate) pal_glitch_active: bool,
    pub(crate) pal_glitch_off: u8,
    pub(crate) pal_glitch_value: u8,
    pub(crate) pal_glitch_dot: u32,
}

impl Ppu {
    pub fn new() -> Ppu {
        Ppu {
            ly: 0,
            mode: 0,
            dot: 0,
            mode_len: 0,
            vblank_interrupts: 0,
            frame_buffer: [0; SCREEN_W * SCREEN_H],
            cgb: false,
            cgb_hw: false,
            bg_pal: [0; 64],
            obj_pal: [0; 64],
            rgb_buffer: vec![0; SCREEN_W * SCREEN_H * 3],
            shadow_lcdc: 0,
            shadow_stat: 0,
            shadow_lyc: 0,
            shadow_wy: 0,
            shadow_wx: 0,
            pending_stat_mode: 0xFF,
            stat_delay: 0,
            mode2_len: MODE2_LEN,
            line_dot: 0,
            mode3_end_line_dot: 0,
            prev_lcdc: 0,
            lcdc_change_dot: u32::MAX,
            engine_tail: false,
            first_line: false,
            bg_fifo: Fifo::default(),
            oam_fifo: Fifo::default(),
            position_in_line: POSITION_IDLE,
            window_y: 0xFF,
            window_tile_x: 0,
            fetcher_y: 0,
            current_tile: 0,
            current_tile_attributes: 0,
            current_tile_data: [0; 2],
            fetcher_state: FETCH_GET_TILE_T1,
            last_tileset: false,
            last_tile_index_address: 0,
            last_tile_data_address: 0,
            data_for_sel_glitch: 0,
            cgb_wx_glitch: false,
            window_is_being_fetched: false,
            line_has_fractional_scrolling: false,
            insert_bg_pixel: false,
            disable_window_pixel_insertion_glitch: false,
            wx_triggered: false,
            wy_triggered: false,
            wy_just_checked: false,
            wx_just_changed: false,
            wx_166_interrupt_glitch: false,
            tile_sel_glitch_ticks: 0,
            lcd_x: 0,
            visible_objs: [0; 10],
            objects_x: [0; 10],
            objects_y: [0; 10],
            n_visible_objs: 0,
            orig_n_visible_objs: 0,
            mode2_y_bus: 0,
            object_flags: 0,
            object_tile_data: [0; 2],
            object_low_line_address: 0,
            during_object_fetch: false,
            object_fetch_aborted: false,
            engine_phase: EnginePhase::Main,
            engine_wait: 0,
            recent: [RecentPixel::default(); 3],
            recent_count: 0,
            pal_glitch_active: false,
            pal_glitch_off: 0,
            pal_glitch_value: 0,
            pal_glitch_dot: 0,
        }
    }

    /// Put the PPU at the state the boot ROM leaves it in: start of mode 2 on
    /// line 0, with the LCD running and registers synchronised.
    pub(crate) fn boot_start(&mut self, io: &mut [u8; 0x80]) {
        self.ly = 0;
        self.mode = 2;
        self.mode_len = MODE2_LEN;
        self.dot = 0;
        io[0x44] = 0;
        let stat = (io[0x41] & 0x78) | 0x02;
        io[0x41] = stat;
        self.shadow_lcdc = io[0x40];
        self.shadow_stat = stat;
        self.shadow_lyc = io[0x45];
        self.shadow_wy = io[0x4A];
        self.shadow_wx = io[0x4B];
        self.first_line = false;
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        self.mode2_len = MODE2_LEN;
        self.line_dot = 0;
        self.engine_tail = false;
        self.reset_engine();
        self.reset_frame_state();
    }

    fn reset_engine(&mut self) {
        self.bg_fifo.clear();
        self.oam_fifo.clear();
        self.position_in_line = POSITION_IDLE;
        self.window_tile_x = 0;
        self.fetcher_state = FETCH_GET_TILE_T1;
        self.line_has_fractional_scrolling = false;
        self.insert_bg_pixel = false;
        self.disable_window_pixel_insertion_glitch = false;
        self.wx_triggered = false;
        self.wy_just_checked = false;
        self.wx_just_changed = false;
        self.wx_166_interrupt_glitch = false;
        self.tile_sel_glitch_ticks = 0;
        self.lcd_x = 0;
        self.n_visible_objs = 0;
        self.orig_n_visible_objs = 0;
        self.during_object_fetch = false;
        self.object_fetch_aborted = false;
        self.engine_phase = EnginePhase::Main;
        self.engine_wait = 0;
        self.pal_glitch_active = false;
    }

    /// Effective LCDC for the engine tick at `line_dot`. DMG mid-line writes
    /// take one more dot to reach the pixel pipeline than our bus boundary.
    fn engine_lcdc(&self, io: &[u8; 0x80], line_dot: u32) -> u8 {
        if !self.cgb_hw && line_dot == self.lcdc_change_dot {
            self.prev_lcdc
        } else {
            io[0x40]
        }
    }

    fn reset_frame_state(&mut self) {
        self.window_y = 0xFF;
        self.wy_triggered = false;
    }

    /// Resolve the address of a palette register (0xFF68-0xFF6B) read.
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
    /// the dot where a pixel leaves the FIFO makes that pixel use the OR of the
    /// previous and new register bytes.
    pub(crate) fn write_dmg_palette(&mut self, addr: u16, value: u8, io: &mut [u8; 0x80]) {
        let off = (addr - 0xFF47) as u8;
        let old = io[0x47 + off as usize];
        io[0x47 + off as usize] = value;
        if old != value && !self.cgb && (self.mode == 3 || self.engine_tail) {
            if self.cgb_hw {
                // CGB hardware completes the write slightly earlier relative
                // to the line clock than this core detects it; repaint the
                // last couple of dots with the new palette.
                self.repaint_recent(io);
            } else {
                // DMG: the coincident pixel uses old OR new.
                self.pal_glitch_active = true;
                self.pal_glitch_off = off;
                self.pal_glitch_value = old | value;
                self.pal_glitch_dot = self.line_dot;
            }
        }
    }

    fn record_recent(&mut self, p: RecentPixel) {
        self.recent[0] = self.recent[1];
        self.recent[1] = self.recent[2];
        self.recent[2] = p;
        if self.recent_count < 3 {
            self.recent_count += 1;
        }
    }

    fn repaint_recent(&mut self, io: &[u8; 0x80]) {
        for i in 0..self.recent_count as usize {
            let p = self.recent[i];
            if !p.valid
                || p.ly != self.ly
                || p.line_dot >= self.line_dot
                || p.line_dot + 1 < self.line_dot
            {
                continue;
            }
            let (shade, pal) = if p.is_obj {
                let reg = if p.palette & 1 != 0 {
                    io[0x49]
                } else {
                    io[0x48]
                };
                ((reg >> (p.color * 2)) & 3, 8 + (p.palette & 1))
            } else {
                ((io[0x47] >> (p.color * 2)) & 3, 0)
            };
            let rgb = self.palette_rgb(pal, shade);
            let idx = p.ly as usize * SCREEN_W + p.x as usize;
            self.frame_buffer[idx] = shade;
            let o = idx * 3;
            self.rgb_buffer[o..o + 3].copy_from_slice(&rgb);
        }
    }

    /// Decode a palette RAM entry into RGB888. `pal_idx` is 0-7 for the BG
    /// palettes or 8-15 for the OBJ palettes; `col` is the 2-bit colour index.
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
            self.shadow_lcdc = new;
            let was_on = old & LCDC_ENABLE != 0;
            let now_on = new & LCDC_ENABLE != 0;
            if !was_on && now_on {
                self.lcd_on(io);
            } else if was_on && !now_on {
                self.lcd_off(io);
            } else if now_on {
                if !self.cgb_hw {
                    self.prev_lcdc = old;
                    self.lcdc_change_dot = self.line_dot;
                }
                if old & LCDC_WIN_ENABLE != 0
                    && new & LCDC_WIN_ENABLE == 0
                    && self.window_is_being_fetched
                {
                    self.disable_window_pixel_insertion_glitch = true;
                }
                if new & LCDC_WIN_ENABLE != 0 && io[0x4A] == self.ly {
                    self.wy_triggered = true;
                }
                if !self.cgb
                    && old & LCDC_OBJ_ENABLE != 0
                    && new & LCDC_OBJ_ENABLE == 0
                    && self.during_object_fetch
                {
                    self.object_fetch_aborted = true;
                }
                if self.cgb_hw
                    && old & LCDC_TILE_DATA != 0
                    && new & LCDC_TILE_DATA == 0
                    && self.mode == 3
                {
                    self.tile_sel_glitch_ticks = 1;
                }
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
            self.shadow_wy = io[0x4A];
            if io[0x40] & LCDC_ENABLE != 0 && io[0x40] & LCDC_WIN_ENABLE != 0 && io[0x4A] == self.ly
            {
                self.wy_triggered = true;
            }
        }

        if io[0x4B] != self.shadow_wx {
            self.shadow_wx = io[0x4B];
            if self.mode == 3 {
                self.wx_just_changed = true;
            }
        }
    }

    fn lcd_on(&mut self, io: &mut [u8; 0x80]) {
        // Line 0 after enable reports mode 0, keeps OAM/VRAM accessible and
        // transitions directly into mode 3 at dot 80; STAT changes immediately.
        self.mode = 0;
        self.mode_len = MODE2_LEN;
        self.first_line = true;
        self.pending_stat_mode = 0xFF;
        self.stat_delay = 0;
        self.dot = 0;
        self.ly = 0;
        self.line_dot = 0;
        self.engine_tail = false;
        io[0x44] = 0;
        self.reset_engine();
        self.reset_frame_state();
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
        self.line_dot = 0;
        self.engine_tail = false;
        io[0x44] = 0;
        self.reset_engine();
        self.reset_frame_state();
        let old = io[0x41];
        let stat = old & !0x03;
        self.write_stat(io, stat);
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
        let mut remaining = cycles;
        while remaining > 0 {
            if self.mode == 3 {
                // The FIFO engine advances one dot at a time.
                if self.pending_stat_mode != 0xFF {
                    self.stat_delay = self.stat_delay.saturating_sub(1);
                    if self.stat_delay == 0 {
                        self.apply_pending_stat(io);
                    }
                }
                let engine_start = if self.cgb_hw {
                    ENGINE_START_DOT - 2
                } else {
                    ENGINE_START_DOT
                };
                if self.dot >= engine_start {
                    self.engine_tick(self.line_dot, io, vram, oam);
                } else {
                    self.wx_just_changed = false;
                    if self.tile_sel_glitch_ticks > 0 {
                        self.tile_sel_glitch_ticks -= 1;
                    }
                }
                self.dot += 1;
                self.line_dot += 1;
                remaining -= 1;
                if self.mode == 3 && self.line_dot >= self.mode3_end_line_dot {
                    self.end_mode3_engine(io);
                }
                continue;
            }
            if self.mode == 0 && self.engine_tail {
                // Drain the last pixels of the line while mode 0 is already
                // being reported.
                self.engine_tick(self.line_dot, io, vram, oam);
                if self.position_in_line == 160 {
                    self.engine_tail = false;
                }
                self.dot += 1;
                self.line_dot += 1;
                remaining -= 1;
                if self.mode_len > 0 && self.dot >= self.mode_len && !self.engine_tail {
                    self.finish_mode(io, oam);
                }
                continue;
            }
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
            self.dot += chunk;
            self.line_dot += chunk;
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
                self.finish_mode(io, oam);
            }
        }
    }

    fn finish_mode(&mut self, io: &mut [u8; 0x80], oam: &[u8; 0xA0]) {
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
            _ => {}
        }
    }

    fn end_mode0(&mut self, io: &mut [u8; 0x80]) {
        self.ly = self.ly.wrapping_add(1);
        io[0x44] = self.ly;
        self.dot = 0;
        self.line_dot = 0;
        self.engine_tail = false;
        let old = io[0x41];

        if self.ly < SCREEN_H as u8 {
            self.mode = 2;
            self.mode2_len = MODE2_LEN;
            self.mode_len = MODE2_LEN;
            self.line_start_wy_check(io);
        } else {
            self.mode = 1;
            self.mode_len = LINE_LEN;
            if self.ly == SCREEN_H as u8 {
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

    fn line_start_wy_check(&mut self, io: &[u8; 0x80]) {
        if io[0x40] & LCDC_WIN_ENABLE != 0 && io[0x4A] == self.ly {
            self.wy_triggered = true;
        }
    }

    fn end_mode1(&mut self, io: &mut [u8; 0x80]) {
        if io[0x40] & LCDC_ENABLE == 0 {
            return;
        }
        self.ly = self.ly.wrapping_add(1);
        self.dot = 0;
        self.line_dot = 0;
        let next = if self.ly == 155 {
            self.ly = 0;
            io[0x44] = 0;
            self.mode = 2;
            // Line 0's mode 2 is four dots shorter than normal lines.
            self.mode2_len = MODE2_LEN - 4;
            self.reset_frame_state();
            self.position_in_line = POSITION_IDLE;
            self.line_has_fractional_scrolling = false;
            self.line_start_wy_check(io);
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

    fn begin_mode3(&mut self, io: &[u8; 0x80], oam: &[u8; 0xA0]) {
        self.mode = 3;
        self.dot = 0;
        // The length is decided when the engine emits the last pixel.
        self.mode_len = 0;
        self.reset_engine();
        self.scan_oam(io[0x40], oam);
        self.mode3_end_line_dot = self.mode2_len + self.predicted_mode3_penalty(io[0x43]);
        self.bg_fifo.clear();
        self.oam_fifo.clear();
        self.bg_fifo.push_bg_row(0, 0, 0, false, false);
        self.position_in_line = POSITION_IDLE;
        self.line_has_fractional_scrolling = false;
        self.fetcher_state = FETCH_GET_TILE_T1;
        self.window_is_being_fetched = false;
        self.wx_triggered = false;
        self.engine_phase = EnginePhase::Main;
        self.engine_wait = 0;
        self.disable_window_pixel_insertion_glitch = false;
    }

    /// Predicted mode-3 duration from the start of mode 3 to STAT mode 0.
    /// Object fetch stalls are counted from the OAM scan result with the
    /// hardware-measured alignment/overlap rules.
    fn predicted_mode3_penalty(&self, scx: u8) -> u32 {
        let scx = scx as i32;
        let low = (scx & 7) as u32;
        let mut total = 0u32;
        let mut last_tile: Option<i32> = None;
        for i in (0..self.n_visible_objs as usize).rev() {
            let raw_x = self.objects_x[i] as i32;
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
                (5 - (pixel_x + scx).rem_euclid(8)).max(0) as u32
            };
            last_tile = Some(tile);
            total += 6 + align;
        }
        let overlap = if total > 0 { 3 } else { 0 };
        let lag = if self.first_line { 0 } else { 4 };
        172 + low + total - overlap + lag
    }

    fn end_mode3_engine(&mut self, io: &mut [u8; 0x80]) {
        // `self.dot` is the number of mode-3 dots up to and including the one
        // that just ended mode 3; the remaining pixels drain in mode 0.
        let mode3_len = self.dot;
        if self.ly == SCREEN_H as u8 - 1 {
            self.window_y = 0xFF;
        }
        if !self.cgb && self.wy_triggered && io[0x40] & LCDC_WIN_ENABLE != 0 && io[0x4B] == 166 {
            self.wx_triggered = true;
            self.window_tile_x = 1;
            self.window_y = self.window_y.wrapping_add(1);
        } else {
            self.wx_triggered = false;
        }
        let mode0 = LINE_LEN - self.mode2_len - mode3_len;
        self.mode = 0;
        self.dot = 0;
        if self.first_line {
            self.first_line = false;
            self.mode_len = mode0 - 4;
        } else {
            self.mode_len = mode0;
        }
        self.engine_tail = self.position_in_line < 160;
        self.apply_stat_mode_now(io, 0);
    }

    /// Select the up-to-10 objects visible on this line during mode 2.
    fn scan_oam(&mut self, lcdc: u8, oam: &[u8; 0xA0]) {
        let height: i32 = if lcdc & LCDC_OBJ_SIZE != 0 { 16 } else { 8 };
        self.visible_objs = [0; 10];
        self.objects_x = [0; 10];
        self.objects_y = [0; 10];
        let mut count = 0usize;
        let y = self.ly as i32;
        for index in 0..40usize {
            if count == 10 {
                break;
            }
            let o = index * 4;
            let oy = oam[o] as i32 - 16;
            if oy <= y && oy + height > y {
                let x = oam[o + 1];
                let mut j = 0usize;
                while j < count && self.objects_x[j] > x {
                    j += 1;
                }
                for k in (j..count).rev() {
                    self.visible_objs[k + 1] = self.visible_objs[k];
                    self.objects_x[k + 1] = self.objects_x[k];
                    self.objects_y[k + 1] = self.objects_y[k];
                }
                self.visible_objs[j] = index as u8;
                self.objects_x[j] = x;
                self.objects_y[j] = oam[o];
                count += 1;
            }
        }
        self.n_visible_objs = count as u8;
        self.orig_n_visible_objs = self.n_visible_objs;
    }

    /// One dot of the FIFO engine. Returns `true` when the last pixel left and
    /// mode 3 is over.
    fn engine_tick(
        &mut self,
        local_dot: u32,
        io: &mut [u8; 0x80],
        vram: &[u8; 0x4000],
        oam: &[u8; 0xA0],
    ) -> bool {
        if self.engine_phase == EnginePhase::Main && self.wx_166_interrupt_glitch {
            // The WX=166 window glitch forces an HBlank STAT line update on
            // the resume dot after the loop body.
            self.wx_166_interrupt_glitch = false;
            if !stat_asserted(io[0x41]) && io[0x41] & 0x08 != 0 {
                io[0x0F] |= 0x02;
            }
        }
        let finished = if self.engine_wait > 0 {
            self.engine_wait -= 1;
            false
        } else {
            match self.engine_phase {
                EnginePhase::Main => self.engine_main(local_dot, io, vram),
                EnginePhase::ObjPre => self.engine_obj_pre(local_dot, io, vram),
                EnginePhase::ObjA => self.engine_obj_a(local_dot, io, vram, oam),
                EnginePhase::ObjB => self.engine_obj_b(local_dot, io, vram),
                EnginePhase::ObjC => self.engine_obj_c(local_dot, io, vram),
                EnginePhase::ObjD => self.engine_obj_d(local_dot, io, vram, oam),
            }
        };
        self.wx_just_changed = false;
        if self.tile_sel_glitch_ticks > 0 {
            self.tile_sel_glitch_ticks -= 1;
        }
        finished
    }

    fn engine_main(&mut self, local_dot: u32, io: &mut [u8; 0x80], vram: &[u8; 0x4000]) -> bool {
        let lcdc = self.engine_lcdc(io, local_dot);
        let pos = self.position_in_line;
        let scx = io[0x43];
        let wx = io[0x4B];
        self.wx_166_interrupt_glitch = false;

        if self.wy_just_checked {
            self.wy_just_checked = false;
        } else if !self.wx_triggered && self.wy_triggered && (lcdc & LCDC_WIN_ENABLE) != 0 {
            let mut activate = false;
            let mut dmg_x_penalty = false;
            if wx == 0 {
                if pos == (-7i8) as u8
                    || (pos == (-16i8) as u8 && (scx & 7) != 0)
                    || ((-15i8) as u8..=(-8i8) as u8).contains(&pos)
                {
                    activate = true;
                }
            } else if wx < 166 + self.cgb_hw as u8 {
                if wx == pos.wrapping_add(7) {
                    activate = true;
                } else if !self.cgb_hw && wx == pos.wrapping_add(6) && !self.wx_just_changed {
                    activate = true;
                    dmg_x_penalty = true;
                }
            }
            if activate {
                self.window_y = self.window_y.wrapping_add(1);
                self.window_tile_x = 0;
                self.bg_fifo.clear();
                if dmg_x_penalty && !self.cgb_hw && self.lcd_x > 0 {
                    self.lcd_x -= 1;
                }
                if wx == 0 && (scx & 7) != 0 && !self.cgb_hw {
                    // One-dot penalty before the window fetch starts.
                    self.wx_triggered = true;
                    self.fetcher_state = FETCH_GET_TILE_T1;
                    self.window_is_being_fetched = true;
                    self.engine_phase = EnginePhase::Main;
                    return false;
                }
                if wx == 166 {
                    self.wx_166_interrupt_glitch = true;
                }
                self.wx_triggered = true;
                self.fetcher_state = FETCH_GET_TILE_T1;
                self.window_is_being_fetched = true;
            } else if !self.cgb_hw && wx == 166 && wx == pos.wrapping_add(7) {
                self.window_y = self.window_y.wrapping_add(1);
            }
        }

        if wx == pos.wrapping_add(7)
            && (!self.cgb_hw || wx == 0)
            && self.wx_triggered
            && !self.window_is_being_fetched
            && self.fetcher_state == FETCH_GET_TILE_T1
            && self.bg_fifo.size == 8
        {
            self.insert_bg_pixel = true;
        }

        // Objects: drop the ones already passed, then decide whether the next
        // one is fetched in this line.
        let match_x = x_for_object_match(pos);
        while self.n_visible_objs != 0 {
            let top = (self.n_visible_objs - 1) as usize;
            if self.objects_x[top] < match_x {
                self.n_visible_objs -= 1;
            } else {
                break;
            }
        }
        let can_fetch = self.n_visible_objs != 0
            && ((lcdc & LCDC_OBJ_ENABLE) != 0 || self.cgb_hw)
            && self.objects_x[(self.n_visible_objs - 1) as usize] == match_x;
        if can_fetch {
            self.during_object_fetch = true;
            self.engine_phase = EnginePhase::ObjPre;
            return self.engine_obj_pre(local_dot, io, vram);
        }
        self.render_and_advance(local_dot, io, vram)
    }

    fn engine_obj_pre(&mut self, local_dot: u32, io: &mut [u8; 0x80], vram: &[u8; 0x4000]) -> bool {
        debug_assert!(self.n_visible_objs > 0);
        if self.object_fetch_aborted {
            return self.abort_object_fetch(local_dot, io, vram);
        }
        if self.fetcher_state < FETCH_GET_TILE_DATA_HIGH_T2 || self.bg_fifo.size == 0 {
            self.advance_fetcher(io, vram);
            return false;
        }
        self.advance_fetcher(io, vram);
        self.engine_phase = EnginePhase::ObjA;
        false
    }

    fn engine_obj_a(
        &mut self,
        local_dot: u32,
        io: &mut [u8; 0x80],
        vram: &[u8; 0x4000],
        oam: &[u8; 0xA0],
    ) -> bool {
        if self.object_fetch_aborted {
            return self.abort_object_fetch(local_dot, io, vram);
        }
        self.advance_fetcher(io, vram);
        let index = self.visible_objs[(self.n_visible_objs - 1) as usize] as usize;
        // OAM tile number and attributes are read now; the object's Y was
        // captured during the mode 2 scan.
        self.mode2_y_bus = oam[index * 4 + 2];
        self.object_flags = oam[index * 4 + 3];
        // A two-dot sleep before the next step.
        self.engine_phase = EnginePhase::ObjB;
        self.engine_wait = 1;
        false
    }

    fn engine_obj_b(&mut self, local_dot: u32, io: &mut [u8; 0x80], vram: &[u8; 0x4000]) -> bool {
        if self.object_fetch_aborted {
            return self.abort_object_fetch(local_dot, io, vram);
        }
        let slot = (self.n_visible_objs - 1) as usize;
        self.object_low_line_address = self.get_object_line_address(
            io[0x40],
            self.objects_y[slot],
            self.mode2_y_bus,
            self.object_flags,
        );
        self.object_tile_data[0] = vram[(self.object_low_line_address as usize) & 0x3FFF];
        self.engine_phase = EnginePhase::ObjC;
        self.engine_wait = 1;
        false
    }

    fn engine_obj_c(&mut self, local_dot: u32, io: &mut [u8; 0x80], vram: &[u8; 0x4000]) -> bool {
        if self.object_fetch_aborted {
            return self.abort_object_fetch(local_dot, io, vram);
        }
        let slot = (self.n_visible_objs - 1) as usize;
        self.during_object_fetch = false;
        self.object_low_line_address = self.get_object_line_address(
            io[0x40],
            self.objects_y[slot],
            self.mode2_y_bus,
            self.object_flags,
        );
        let addr = (self.object_low_line_address as usize + 1) & 0x3FFF;
        self.object_tile_data[1] = vram[addr];
        self.data_for_sel_glitch = vram[addr];
        self.engine_phase = EnginePhase::ObjD;
        false
    }

    fn engine_obj_d(
        &mut self,
        local_dot: u32,
        io: &mut [u8; 0x80],
        vram: &[u8; 0x4000],
        _oam: &[u8; 0xA0],
    ) -> bool {
        if self.object_fetch_aborted {
            return self.abort_object_fetch(local_dot, io, vram);
        }
        let slot = (self.n_visible_objs - 1) as usize;
        let palette = if self.cgb {
            self.object_flags & 7
        } else if self.object_flags & 0x10 != 0 {
            1
        } else {
            0
        };
        let priority = if self.cgb_hw {
            self.visible_objs[slot]
        } else {
            0
        };
        self.oam_fifo.overlay_object_row(
            self.object_tile_data[0],
            self.object_tile_data[1],
            palette,
            self.object_flags & 0x80 != 0,
            priority,
            self.object_flags & 0x20 != 0,
        );
        self.data_for_sel_glitch = vram[(self.object_low_line_address as usize + 1) & 0x3FFF];
        self.n_visible_objs -= 1;
        let match_x = x_for_object_match(self.position_in_line);
        let can_fetch = self.n_visible_objs != 0
            && ((self.engine_lcdc(io, local_dot) & LCDC_OBJ_ENABLE) != 0 || self.cgb_hw)
            && self.objects_x[(self.n_visible_objs - 1) as usize] == match_x;
        if can_fetch {
            self.during_object_fetch = true;
            self.engine_phase = EnginePhase::ObjPre;
            return self.engine_obj_pre(local_dot, io, vram);
        }
        self.render_and_advance(local_dot, io, vram)
    }

    fn abort_object_fetch(
        &mut self,
        local_dot: u32,
        io: &mut [u8; 0x80],
        vram: &[u8; 0x4000],
    ) -> bool {
        self.object_fetch_aborted = false;
        self.during_object_fetch = false;
        self.render_pixel_if_possible(local_dot, io);
        self.advance_fetcher(io, vram);
        self.engine_phase = EnginePhase::Main;
        self.position_in_line == 160
    }

    /// Render one pixel if possible, advance the fetcher, and report whether
    /// the last pixel has left (which ends mode 3).
    fn render_and_advance(
        &mut self,
        local_dot: u32,
        io: &mut [u8; 0x80],
        vram: &[u8; 0x4000],
    ) -> bool {
        self.render_pixel_if_possible(local_dot, io);
        self.advance_fetcher(io, vram);
        self.engine_phase = EnginePhase::Main;
        false
    }

    fn render_pixel_if_possible(&mut self, local_dot: u32, io: &[u8; 0x80]) {
        let lcdc = self.engine_lcdc(io, local_dot);
        // Pending object at X=0 blocks rendering (including scroll adjustment).
        if self.n_visible_objs != 0
            && ((lcdc & LCDC_OBJ_ENABLE) != 0 || self.cgb_hw)
            && self.objects_x[(self.n_visible_objs - 1) as usize] == 0
        {
            return;
        }
        if self.bg_fifo.size == 0 {
            return;
        }
        let fifo_item = if self.insert_bg_pixel {
            self.insert_bg_pixel = false;
            FifoItem::default()
        } else {
            self.bg_fifo.pop()
        };
        let mut bg_priority = fifo_item.bg_priority;
        let mut draw_oam = false;
        let mut oam_item = FifoItem::default();
        if self.oam_fifo.size > 0 {
            oam_item = self.oam_fifo.pop();
            if oam_item.pixel != 0 && (lcdc & LCDC_OBJ_ENABLE) != 0 {
                draw_oam = true;
                bg_priority |= oam_item.bg_priority;
            }
        }

        let pos = self.position_in_line;
        if pos.wrapping_add(16) < 8 {
            if pos == (-17i8) as u8 {
                self.position_in_line = (-16i8) as u8;
            } else if (pos & 7) == (io[0x43] & 7)
                || (self.window_is_being_fetched && (pos & 7) == 6 && (io[0x43] & 7) == 7)
            {
                self.position_in_line = (-8i8) as u8;
            } else if pos == (-9i8) as u8 {
                self.position_in_line = (-16i8) as u8;
                return;
            } else {
                self.line_has_fractional_scrolling = true;
            }
        }
        self.window_is_being_fetched = false;

        if self.position_in_line >= 160 {
            self.position_in_line = self.position_in_line.wrapping_add(1);
            return;
        }

        let mut bg_enabled = true;
        if lcdc & LCDC_BG_ENABLE == 0 {
            if self.cgb {
                bg_priority = false;
            } else {
                bg_enabled = false;
            }
        }

        // Effective DMG palette registers, including a write landing on this
        // very dot (old OR new on the coincident pixel).
        let mut bgp = io[0x47];
        let mut obp0 = io[0x48];
        let mut obp1 = io[0x49];
        if self.pal_glitch_active && self.pal_glitch_dot == local_dot {
            match self.pal_glitch_off {
                0 => bgp = self.pal_glitch_value,
                1 => obp0 = self.pal_glitch_value,
                2 => obp1 = self.pal_glitch_value,
                _ => {}
            }
        }

        let x = self.lcd_x;
        if x < SCREEN_W as u8 && self.ly < SCREEN_H as u8 {
            let idx = self.ly as usize * SCREEN_W + x as usize;
            let (shade, rgb, rec_color, rec_palette, rec_is_obj) = if self.cgb {
                let pixel = if bg_enabled { fifo_item.pixel } else { 0 };
                let mut color = fifo_item.pixel;
                let mut palette = fifo_item.palette & 7;
                let mut is_obj = false;
                if pixel == 0 || !bg_priority {
                    if draw_oam {
                        color = oam_item.pixel;
                        palette = oam_item.palette & 7;
                        is_obj = true;
                    } else if pixel == 0 {
                        color = 0;
                    }
                }
                let pal = if is_obj { 8 + palette } else { palette };
                (color, self.palette_rgb(pal, color), color, palette, is_obj)
            } else {
                let pixel = if bg_enabled { fifo_item.pixel } else { 0 };
                if pixel != 0 && bg_priority {
                    draw_oam = false;
                }
                if draw_oam {
                    let reg = if oam_item.palette & 1 != 0 {
                        obp1
                    } else {
                        obp0
                    };
                    let shade = (reg >> (oam_item.pixel * 2)) & 3;
                    let pal = 8 + (oam_item.palette & 1);
                    (
                        shade,
                        self.palette_rgb(pal, shade),
                        oam_item.pixel,
                        oam_item.palette & 1,
                        true,
                    )
                } else {
                    let shade = (bgp >> (pixel * 2)) & 3;
                    (shade, self.palette_rgb(0, shade), pixel, 0, false)
                }
            };
            self.frame_buffer[idx] = shade;
            let o = idx * 3;
            self.rgb_buffer[o..o + 3].copy_from_slice(&rgb);
            self.record_recent(RecentPixel {
                line_dot: local_dot,
                x,
                ly: self.ly,
                valid: true,
                is_obj: rec_is_obj,
                color: rec_color,
                palette: rec_palette,
            });
        }
        self.position_in_line = self.position_in_line.wrapping_add(1);
        self.lcd_x = self.lcd_x.wrapping_add(1);
    }

    fn update_wx_glitch(&mut self, io: &[u8; 0x80]) {
        if !self.cgb_hw {
            self.cgb_wx_glitch = false;
            return;
        }
        if io[0x40] & LCDC_WIN_ENABLE == 0 || !self.wy_triggered {
            self.cgb_wx_glitch = false;
            return;
        }
        let wx = io[0x4B];
        let pos = self.position_in_line;
        if wx == 0 {
            self.cgb_wx_glitch = pos.wrapping_add(16) <= 8
                || (pos == (-7i8) as u8 && self.line_has_fractional_scrolling);
            return;
        }
        self.cgb_wx_glitch = pos
            .wrapping_add(7)
            .wrapping_add(self.window_is_being_fetched as u8)
            == wx;
    }

    fn data_for_tile_sel_glitch(&mut self) -> (u8, bool) {
        // `should_use` and `cgb_d_glitch` in SameBoy's data_for_tile_sel_glitch.
        if self.last_tileset {
            return (self.current_tile, !(self.current_tile & 0x80 != 0));
        }
        (self.data_for_sel_glitch, true)
    }

    fn tile_data_address(&self, io: &[u8; 0x80]) -> u16 {
        let mut tile_address: u16 = if io[0x40] & LCDC_TILE_DATA != 0 {
            (self.current_tile as u16) * 0x10
        } else {
            (self.current_tile as i8 as i32 * 0x10 + 0x1000) as u16
        };
        if self.current_tile_attributes & 8 != 0 {
            tile_address = tile_address.wrapping_add(0x2000);
        }
        // CPU CGB C and DMG read SCY again when the tile data is fetched;
        // only CGB-D and newer cache it from the tile-index phase.
        let y = if self.wx_triggered {
            self.window_y
        } else {
            self.ly.wrapping_add(io[0x42])
        };
        let y_flip = if self.current_tile_attributes & 0x40 != 0 {
            7
        } else {
            0
        };
        tile_address.wrapping_add(((y & 7) ^ y_flip) as u16 * 2)
    }

    fn advance_fetcher(&mut self, io: &mut [u8; 0x80], vram: &[u8; 0x4000]) {
        match self.fetcher_state {
            FETCH_GET_TILE_T1 => {
                self.update_wx_glitch(io);
                let lcdc = io[0x40];
                let mut map: u16 = 0x1800;
                if lcdc & LCDC_WIN_ENABLE == 0 {
                    self.wx_triggered = false;
                }
                let use_high_map = if self.wx_triggered {
                    lcdc & LCDC_WIN_MAP != 0
                } else {
                    lcdc & LCDC_BG_MAP != 0
                };
                if use_high_map {
                    map = 0x1C00;
                }
                let y = if self.wx_triggered {
                    self.window_y
                } else {
                    self.ly.wrapping_add(io[0x42])
                };
                let scx = io[0x43];
                let pos = self.position_in_line;
                let x: u8 = if self.wx_triggered {
                    self.window_tile_x
                } else if pos.wrapping_add(16) < 8 {
                    scx >> 3
                } else {
                    let sub = (self.cgb_hw && !self.during_object_fetch) as u32;
                    ((((scx as u32) + (pos as u32) + 8 - sub) / 8) & 0x1F) as u8
                };
                self.fetcher_y = y;
                self.last_tile_index_address =
                    map.wrapping_add(x as u16).wrapping_add((y as u16 / 8) * 32);
                self.fetcher_state = FETCH_GET_TILE_T2;
            }
            FETCH_GET_TILE_T2 => {
                if !self.cgb_wx_glitch {
                    let addr = self.last_tile_index_address as usize & 0x3FFF;
                    self.current_tile = vram[addr];
                    if self.cgb_hw {
                        self.current_tile_attributes = vram[(addr + 0x2000) & 0x3FFF];
                    } else {
                        self.current_tile_attributes = 0;
                    }
                }
                self.fetcher_state = FETCH_GET_TILE_DATA_LOWER_T1;
            }
            FETCH_GET_TILE_DATA_LOWER_T1 => {
                self.update_wx_glitch(io);
                self.last_tileset = io[0x40] & LCDC_TILE_DATA != 0;
                self.last_tile_data_address = self.tile_data_address(io);
                self.fetcher_state = FETCH_GET_TILE_DATA_LOWER_T2;
            }
            FETCH_GET_TILE_DATA_LOWER_T2 => {
                if self.cgb_wx_glitch {
                    self.current_tile_data[0] = self.current_tile_data[1];
                } else {
                    let mut use_glitched = false;
                    if self.tile_sel_glitch_ticks > 0 {
                        let (data, should_use) = self.data_for_tile_sel_glitch();
                        self.current_tile_data[0] = data;
                        use_glitched = should_use;
                    }
                    if !use_glitched {
                        self.current_tile_data[0] =
                            vram[self.last_tile_data_address as usize & 0x3FFF];
                    }
                    if self.last_tileset && self.tile_sel_glitch_ticks > 0 {
                        self.data_for_sel_glitch =
                            vram[self.last_tile_data_address as usize & 0x3FFF];
                    }
                }
                self.fetcher_state = FETCH_GET_TILE_DATA_HIGH_T1;
            }
            FETCH_GET_TILE_DATA_HIGH_T1 => {
                self.update_wx_glitch(io);
                self.last_tileset = io[0x40] & LCDC_TILE_DATA != 0;
                self.last_tile_data_address = self.tile_data_address(io).wrapping_add(1);
                self.fetcher_state = FETCH_GET_TILE_DATA_HIGH_T2;
            }
            FETCH_GET_TILE_DATA_HIGH_T2 | FETCH_PUSH => {
                if self.fetcher_state == FETCH_GET_TILE_DATA_HIGH_T2 {
                    if self.cgb_wx_glitch {
                        self.current_tile_data[1] = self.current_tile_data[0];
                        self.fetcher_state = FETCH_PUSH;
                        if self.wx_triggered {
                            self.window_tile_x = self.window_tile_x.wrapping_add(1) & 0x1F;
                        }
                        return;
                    }
                    let mut use_glitched = false;
                    if self.tile_sel_glitch_ticks > 0 {
                        let (data, should_use) = self.data_for_tile_sel_glitch();
                        self.current_tile_data[1] = data;
                        use_glitched = should_use;
                    }
                    if !use_glitched {
                        let data = vram[self.last_tile_data_address as usize & 0x3FFF];
                        self.data_for_sel_glitch = data;
                        self.current_tile_data[1] = data;
                    }
                    if self.last_tileset && self.tile_sel_glitch_ticks > 0 {
                        self.data_for_sel_glitch =
                            vram[self.last_tile_data_address as usize & 0x3FFF];
                    }
                    if self.wx_triggered {
                        self.window_tile_x = self.window_tile_x.wrapping_add(1) & 0x1F;
                    }
                    self.fetcher_state = FETCH_PUSH;
                }
                // Push state: retried every dot until the background FIFO is
                // empty.
                if self.bg_fifo.size > 0 {
                    return;
                }
                if self.wy_triggered
                    && io[0x40] & LCDC_WIN_ENABLE == 0
                    && !self.cgb_hw
                    && !self.disable_window_pixel_insertion_glitch
                {
                    let mut logical_position = self.position_in_line.wrapping_add(7);
                    if logical_position > 167 {
                        logical_position = 0;
                    }
                    if io[0x4B] == logical_position {
                        self.bg_fifo.read_end = self.bg_fifo.read_end.wrapping_sub(1) & 7;
                        self.bg_fifo.items[(self.bg_fifo.read_end as usize) & 7] =
                            FifoItem::default();
                        self.bg_fifo.size = 1;
                        return;
                    }
                }
                self.bg_fifo.push_bg_row(
                    self.current_tile_data[0],
                    self.current_tile_data[1],
                    self.current_tile_attributes & 7,
                    self.current_tile_attributes & 0x80 != 0,
                    self.current_tile_attributes & 0x20 != 0,
                );
                self.fetcher_state = FETCH_GET_TILE_T1;
            }
            _ => self.fetcher_state = FETCH_GET_TILE_T1,
        }
    }

    fn get_object_line_address(&self, lcdc: u8, y: u8, tile: u8, flags: u8) -> u16 {
        let height_16 = lcdc & LCDC_OBJ_SIZE != 0;
        let mask = if height_16 { 0xF } else { 7 };
        let mut tile_y = self.ly.wrapping_sub(y) & mask;
        if flags & 0x40 != 0 {
            tile_y ^= mask;
        }
        let tile_base = if height_16 { tile & 0xFE } else { tile };
        let mut line_address = (tile_base as u16) * 0x10 + tile_y as u16 * 2;
        if self.cgb && flags & 8 != 0 {
            line_address = line_address.wrapping_add(0x2000);
        }
        line_address
    }
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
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

    fn step_dots(
        ppu: &mut Ppu,
        dots: u32,
        io: &mut [u8; 0x80],
        vram: &mut [u8; 0x4000],
        oam: &mut [u8; 0xA0],
    ) {
        let mut left = dots;
        while left > 0 {
            let n = left.min(4);
            ppu.step(n, io, vram, oam);
            left -= n;
        }
    }

    #[test]
    fn mode_timings_follow_dot_clock() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        ppu.step(79, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 2, "still mode 2 at dot 79");
        ppu.step(5, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 3, "STAT reports mode 3 four dots later");
        // Mode 3 STAT begins at line dot 84; with no scroll the FIFO engine
        // emits the last pixel during line dot 255, so mode 0 starts at the
        // line dot 256 boundary.
        step_dots(&mut ppu, 171, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.mode, 3, "engine still running before line dot 256");
        step_dots(&mut ppu, 1, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.mode, 0, "internal mode 0 at line dot 256");
        assert_eq!(io[0x41] & 3, 0, "STAT mode 0 immediately");
        step_dots(&mut ppu, 199, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 0, "still line 0 at dot 455");
        step_dots(&mut ppu, 1, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 1, "LY advances at the line boundary");
        assert_eq!(io[0x44], 1);
        assert_eq!(io[0x41] & 3, 0, "STAT still mode 0 during the 4-dot lag");
        step_dots(&mut ppu, 4, &mut io, &mut vram, &mut oam);
        assert_eq!(io[0x41] & 3, 2, "mode 2 reaches STAT 4 dots later");
    }

    #[test]
    fn mode3_length_includes_fine_scroll() {
        for scx_low in [0u32, 1, 3, 7] {
            let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
            io[0x43] = scx_low as u8;
            step_dots(&mut ppu, 80, &mut io, &mut vram, &mut oam);
            assert_eq!(ppu.mode, 3);
            // Pixel x is popped at local dot 11 + 8 + x + scx_low. Mode 3 ends
            // when pixel 156 has left (position 157); the last three pixels
            // drain during mode 0.
            let end_dot = ENGINE_START_DOT + 8 + 156 + scx_low;
            step_dots(&mut ppu, end_dot, &mut io, &mut vram, &mut oam);
            assert_eq!(ppu.mode, 3, "scx_low={scx_low}");
            step_dots(&mut ppu, 1, &mut io, &mut vram, &mut oam);
            assert_eq!(ppu.mode, 0, "scx_low={scx_low}");
            assert_eq!(io[0x41] & 3, 0);
            assert_eq!(ppu.mode_len, LINE_LEN - MODE2_LEN - (end_dot + 1));
        }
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
    fn engine_draws_background_tile_row() {
        let (mut io, mut vram, mut oam, mut ppu) = stepping_ppu();
        io[0x47] = 0xE4; // BGP: colour 1 -> shade 1, colour 2 -> shade 2
                         // Tile 0 is colour 1 everywhere; the BG map points line 0 at tile 0.
        vram[0x00] = 0xFF;
        for i in 0..32 {
            vram[0x1800 + i] = 0;
        }
        // Tile 1 is colour 2 everywhere, map column 1 uses it.
        for i in 0..8 {
            vram[0x10 + i * 2 + 1] = 0xFF;
        }
        vram[0x1801] = 1;
        ppu.step(80 + 300, &mut io, &mut vram, &mut oam);
        eprintln!(
            "dbg mode={} dot={} pos={} lcd_x={} fetch={} fifo={} fb0..10={:?}",
            ppu.mode,
            ppu.dot,
            ppu.position_in_line,
            ppu.lcd_x,
            ppu.fetcher_state,
            ppu.bg_fifo.size,
            &ppu.frame_buffer[..10]
        );
        assert_eq!(ppu.frame_buffer[0], 1);
        assert_eq!(ppu.frame_buffer[7], 1);
        assert_eq!(ppu.frame_buffer[8], 2);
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
        ppu.step(80 + 300, &mut io, &mut vram, &mut oam);
        let at = |x: usize| &ppu.rgb_buffer[x * 3..x * 3 + 3];
        assert_eq!(
            at(8),
            &[255, 0, 0],
            "priority sprite is hidden behind BG: {:?} fb={}",
            at(8),
            ppu.frame_buffer[8]
        );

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
        ppu2.step(80 + 300, &mut io2, &mut vram2, &mut oam2);
        let at2 = |x: usize| &ppu2.rgb_buffer[x * 3..x * 3 + 3];
        assert_eq!(
            at2(8),
            &[0, 255, 0],
            "non-priority sprite draws over BG: {:?} fb={}",
            at2(8),
            ppu2.frame_buffer[8]
        );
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
                    assert_eq!(stat, exp_stat, "STAT at pass {pass} sample {i}: got {stat:02x} want {exp_stat:02x} dot={target} ly={ly}");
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
        // Run 144 complete lines to enter mode 1 at LY=144.
        for _ in 0..SCREEN_H {
            step_dots(&mut ppu, LINE_LEN, &mut io, &mut vram, &mut oam);
        }
        assert_eq!(ppu.ly, 144);
        assert_eq!(io[0x44], 144);
        // Wait until the internal line is 153 (after 9 more full lines).
        for _ in 0..9 {
            step_dots(&mut ppu, LINE_LEN, &mut io, &mut vram, &mut oam);
        }
        assert_eq!(ppu.ly, 153);
        // Line 153 lasts 8 dots, then LY=154 reads 0 for 448 dots.
        step_dots(&mut ppu, 8, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 154);
        assert_eq!(io[0x44], 0);
        step_dots(&mut ppu, 448, &mut io, &mut vram, &mut oam);
        assert_eq!(ppu.ly, 0, "next frame line 0");
        assert_eq!(io[0x44], 0);
    }
}

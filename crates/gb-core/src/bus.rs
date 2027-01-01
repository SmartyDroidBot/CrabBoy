//! Game Boy memory bus.
//!
//! Routes reads/writes across the full 16-bit address space and drives the
//! clocked devices (timer, PPU, APU). The CPU executes against the concrete
//! `gb_core::bus::Bus`.

use crate::cartridge::Cartridge;
use crate::devices::joypad::Joypad;
use crate::devices::ppu::Ppu;
use crate::devices::timer::Timer;

/// CGB boot-ROM default compatibility palette (combination index 0, used for
/// monochrome games that are not in the boot ROM's title database):
/// OBJ palettes 0 and 1 = palette 4, BG palette 0 = palette 29.
const BOOT_PAL_OBJ: [u8; 8] = [0xFF, 0x7F, 0x1F, 0x42, 0xF2, 0x1C, 0x00, 0x00];
const BOOT_PAL_BG: [u8; 8] = [0xFF, 0x7F, 0xEF, 0x1B, 0x80, 0x61, 0x00, 0x00];

/// `dma_next` value for the cycle between the DMA register write and the
/// first byte.
const DMA_WARMUP: u8 = 0xFF;
/// `dma_next` value while no transfer runs.
const DMA_IDLE: u8 = 0xA1;

pub struct Bus {
    pub cart: Cartridge,
    /// 8 banks of 8 KiB WRAM (0x8000 bytes). Bank 0 is always at C000–CFFF;
    /// D000–DFFF selects bank 1–7 via SVBK (0xFF70).
    pub wram: [u8; 0x8000],
    /// 2 banks of 8 KiB VRAM (0x4000 bytes); VBK (0xFF4F) selects the bank the
    /// CPU reads/writes. The PPU reads both banks.
    pub vram: [u8; 0x4000],
    pub oam: [u8; 0xA0],
    pub io: [u8; 0x80],
    pub hram: [u8; 0x80],
    pub ie: u8,
    pub joypad: Joypad,
    pub ppu: Ppu,
    pub timer: Timer,
    pub apu: crate::devices::apu::Apu,
    pub serial_buf: Vec<u8>,
    /// Whether the loaded cartridge requests CGB (color) rendering.
    pub is_cgb: bool,
    /// Whether the CPU is in double-speed mode (8.39 MHz).
    pub double_speed: bool,
    /// Carry accumulator for halving device cycles in double-speed mode.
    pub(crate) dev_accum: u32,
    pub(crate) dma_source: u16,
    /// Next OAM byte the DMA engine writes: `DMA_WARMUP` for the cycle after
    /// the register write, `0..=0x9F` while copying, `0xA0` for the final
    /// cycle in which OAM is still unavailable, `DMA_IDLE` otherwise.
    pub(crate) dma_next: u8,
    /// Whether this transfer was started while the previous one still ran;
    /// OAM then stays unavailable through the warm-up cycle.
    pub(crate) dma_restarting: bool,
    /// T-cycles accumulated toward the next DMA M-cycle.
    pub(crate) dma_phase: u32,
    /// Bits shifted so far in the current serial transfer (0 when idle).
    pub(crate) serial_bits: u8,
    /// The byte in SB when the transfer started; it is what the other end
    /// (and `serial_buf`) receives.
    pub(crate) serial_out: u8,
    /// HDMA (CGB) state.
    pub(crate) hdma_active: bool,
    pub(crate) hdma_hblank: bool,
    pub(crate) hdma_len: u16,
    pub(crate) hdma_src: usize,
    pub(crate) hdma_dst: usize,
    pub(crate) hdma_done_this_hblank: bool,
}

/// The console a cartridge runs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    /// Game Boy (DMG).
    Dmg,
    /// Game Boy Color, including its DMG compatibility mode for plain carts.
    Cgb,
}

impl Model {
    /// The model the cartridge header asks for.
    pub fn for_cart(cart: &Cartridge) -> Model {
        if cart.is_cgb() {
            Model::Cgb
        } else {
            Model::Dmg
        }
    }
}

impl Bus {
    pub fn new(cart: Cartridge) -> Bus {
        let model = Model::for_cart(&cart);
        Bus::new_with_model(cart, model)
    }

    pub fn new_with_model(cart: Cartridge, model: Model) -> Bus {
        let is_cgb = model == Model::Cgb;
        let mut bus = Bus {
            cart,
            wram: [0; 0x8000],
            vram: [0; 0x4000],
            oam: [0; 0xA0],
            io: [0; 0x80],
            hram: [0; 0x80],
            ie: 0x00,
            joypad: Joypad::new(),
            ppu: Ppu::new(),
            timer: Timer::new(),
            apu: crate::devices::apu::Apu::new(),
            serial_buf: Vec::new(),
            is_cgb,
            double_speed: false,
            dev_accum: 0,
            dma_source: 0,
            dma_next: DMA_IDLE,
            dma_restarting: false,
            dma_phase: 0,
            serial_bits: 0,
            serial_out: 0,
            hdma_active: false,
            hdma_hblank: false,
            hdma_len: 0,
            hdma_src: 0,
            hdma_dst: 0,
            hdma_done_this_hblank: false,
        };
        // Only a CGB cartridge on CGB hardware gets CGB colour rendering; a
        // DMG cartridge on CGB hardware runs in DMG compatibility mode.
        bus.ppu.cgb = is_cgb && bus.cart.cgb_flag != 0;
        bus.ppu.cgb_hw = is_cgb;
        bus.boot_state();
        if bus.ppu.cgb {
            // The CGB boot ROM clears palette RAM to white before handing
            // over to a colour cartridge.
            for p in 0..32 {
                bus.ppu.bg_pal[p * 2] = 0xFF;
                bus.ppu.bg_pal[p * 2 + 1] = 0x7F;
                bus.ppu.obj_pal[p * 2] = 0xFF;
                bus.ppu.obj_pal[p * 2 + 1] = 0x7F;
            }
        } else {
            // Simulate the CGB boot ROM's default palette upload for
            // monochrome games (and the DMG frontend colourisation).
            for p in 0..8 {
                bus.ppu.bg_pal[p * 8..p * 8 + 8].copy_from_slice(&BOOT_PAL_BG);
                bus.ppu.obj_pal[p * 8..p * 8 + 8].copy_from_slice(&BOOT_PAL_OBJ);
            }
        }
        bus
    }

    /// The register and device state the boot ROM leaves behind, as measured
    /// by mooneye's boot_div and boot_hwio tests: DIV's phase, the pending
    /// VBlank flag, the sound registers after the start-up chime and the
    /// LCD at the top of the frame.
    fn boot_state(&mut self) {
        self.io[0x00] = if self.is_cgb { 0xFF } else { 0xCF };
        self.io[0x07] = 0xF8;
        self.io[0x0F] = 0xE1;
        self.io[0x40] = 0x91; // LCD on, BG + OBJ enabled
        self.io[0x47] = 0xFC;
        if self.is_cgb {
            self.io[0x4C] = 0xFF;
            self.io[0x68] = 0x08;
            self.io[0x6A] = 0x10;
            self.io[0x6C] = 0xFF;
            self.io[0x74] = 0xFF;
            self.io[0x75] = 0x00;
        }
        self.timer.div_counter = if self.is_cgb { 0x2678 } else { 0xABCC };
        self.io[0x04] = (self.timer.div_counter >> 8) as u8;
        for (reg, value) in [
            (0xFF26, 0x80),
            (0xFF11, 0x80),
            (0xFF12, 0xF3),
            (0xFF25, 0xF3),
            (0xFF24, 0x77),
            (0xFF13, 0xC1),
            (0xFF14, 0x87),
        ] {
            let io = &mut self.io;
            self.apu.write(reg, value, io);
        }
        // The LCD is at the start of mode 2 on line 0.
        self.ppu.boot_start(&mut self.io);
        self.init_post_boot_vram();
    }

    /// Reproduce what the boot ROM leaves in VRAM: the decompressed Nintendo
    /// logo (tiles 1..24), the registered-trademark tile at tile 25, and on
    /// DMG the tile map entries left by the boot logo scroll. Software such
    /// as the Mealybug PPU tests relies on tile 25 being present.
    fn init_post_boot_vram(&mut self) {
        for i in 0..0x30 {
            let byte = self.cart.rom.get(0x104 + i).copied().unwrap_or(0);
            let mut out0 =
                (byte & 0x80) | ((byte & 0x40) >> 1) | ((byte & 0x20) >> 2) | ((byte & 0x10) >> 3);
            out0 |= out0 >> 1;
            let mut out1 =
                ((byte & 0x08) << 3) | ((byte & 0x04) << 2) | ((byte & 0x02) << 1) | (byte & 0x01);
            out1 |= out1 << 1;
            let o = 0x10 + i * 8;
            self.vram[o] = out0;
            self.vram[o + 2] = out0;
            self.vram[o + 4] = out1;
            self.vram[o + 6] = out1;
        }
        const TRADEMARK: [u8; 8] = [0x3C, 0x42, 0xB9, 0xA5, 0xB9, 0xA5, 0x42, 0x3C];
        for (i, &b) in TRADEMARK.iter().enumerate() {
            self.vram[0x190 + i * 2] = b;
            self.vram[0x191 + i * 2] = 0;
        }
        if !self.is_cgb {
            for i in 0..12 {
                self.vram[0x1904 + i] = (i + 1) as u8;
                self.vram[0x1924 + i] = (i + 13) as u8;
            }
            self.vram[0x1910] = 0x19;
        }
    }

    pub fn dma_active(&self) -> bool {
        self.dma_next != DMA_IDLE
    }

    /// OAM reads return $FF from the cycle after the warm-up until the cycle
    /// after the last byte lands; a restarted transfer never reopens it.
    fn oam_blocked(&self) -> bool {
        self.dma_active() && (self.dma_next != 0 || self.dma_restarting)
    }

    /// Which bus an address sits on: the external bus (cartridge and, on the
    /// DMG, work RAM), video RAM, or the CGB's separate work RAM bus.
    fn bus_for(&self, addr: u16) -> u8 {
        match addr {
            0x8000..=0x9FFF => 1,
            0xC000..=0xFDFF if self.is_cgb => 2,
            _ => 0,
        }
    }

    /// While the DMA engine drives a bus, a CPU access on the same bus sees
    /// the byte the engine transferred last instead of its own.
    fn dma_conflict(&self, addr: u16) -> Option<u16> {
        if !self.dma_active() || self.dma_next == DMA_WARMUP || self.dma_next == 0 {
            return None;
        }
        if addr >= 0xFE00 {
            return None;
        }
        let src = self.dma_source.wrapping_add(self.dma_next as u16);
        if addr == src || self.bus_for(addr) != self.bus_for(src) {
            return None;
        }
        Some(src.wrapping_sub(1))
    }

    /// Offset into `wram` for a CPU access to C000–FDFF. Bank 0 always covers
    /// C000–CFFF; D000–DFFF selects SVBK bank 1–7 (SVBK value 0 acts as bank
    /// 1). E000–FDFF mirrors C000–DFFF.
    fn wram_offset(&self, addr: u16) -> usize {
        let a = if addr >= 0xE000 { addr - 0x2000 } else { addr };
        if a < 0xD000 {
            (a - 0xC000) as usize
        } else {
            let s = self.io[0x70] & 0x07;
            let bank = if s == 0 { 1 } else { s as usize };
            bank * 0x1000 + (a - 0xD000) as usize
        }
    }

    fn vram_offset(&self, addr: u16) -> usize {
        (self.io[0x4F] as usize & 1) * 0x2000 + (addr - 0x8000) as usize
    }

    pub fn read(&self, addr: u16) -> u8 {
        if let Some(src) = self.dma_conflict(addr) {
            return self.read_transfer(src);
        }
        match addr {
            0x0000..=0x7FFF => self.cart.read(addr),
            0x8000..=0x9FFF if self.ppu.vram_locked() => 0xFF,
            0x8000..=0x9FFF => self.vram[self.vram_offset(addr)],
            0xA000..=0xBFFF => self.cart.read_ram(addr),
            0xC000..=0xDFFF => self.wram[self.wram_offset(addr)],
            0xE000..=0xFDFF => self.wram[self.wram_offset(addr)],
            // OAM is inaccessible in modes 2/3 and while the DMA engine
            // writes it.
            0xFE00..=0xFE9F if self.oam_blocked() || self.ppu.oam_locked() => 0xFF,
            0xFE00..=0xFE9F => self.oam[(addr - 0xFE00) as usize],
            0xFEA0..=0xFEFF => 0x00,
            0xFF00 => self.joypad.read(self.io[0x00]) | 0xC0,
            0xFF01 => self.io[0x01],
            0xFF02 => self.io[0x02] | 0x7E,
            0xFF03 | 0xFF08..=0xFF0E => 0xFF,
            0xFF04..=0xFF06 => self.io[(addr - 0xFF00) as usize],
            0xFF07 => self.io[0x07] | 0xF8,
            0xFF0F => self.io[0x0F] | 0xE0,
            0xFF10..=0xFF3F => self.apu.read(addr, &self.io),
            0xFF41 => self.io[0x41] | 0x80,
            // The CGB registers do not exist on the DMG.
            0xFF4C..=0xFF7F if !self.is_cgb => 0xFF,
            0xFF4C => 0xFF,
            0xFF4D => {
                if !self.ppu.cgb {
                    return 0xFF;
                }
                let speed = if self.double_speed { 0x80 } else { 0 };
                (self.io[0x4D] & 0x01) | speed | 0x7E
            }
            0xFF4F => self.io[0x4F] | 0xFE,
            0xFF51..=0xFF54 | 0xFF56 => 0xFF,
            0xFF55 => {
                if !self.ppu.cgb {
                    0xFF
                } else {
                    let steps = self.hdma_len.div_ceil(16);
                    let bit7 = if self.hdma_active || self.hdma_hblank {
                        0
                    } else {
                        0x80
                    };
                    bit7 | (steps.wrapping_sub(1) & 0x7F) as u8
                }
            }
            0xFF6C | 0xFF74 => 0xFF,
            0xFF72 | 0xFF73 => self.io[(addr - 0xFF00) as usize],
            0xFF75 => (self.io[0x75] & 0x70) | 0x8F,
            0xFF76 | 0xFF77 => 0x00,
            0xFF68..=0xFF6B => self.ppu.read_pal_reg(addr, &self.io),
            0xFF70 => {
                if self.ppu.cgb {
                    self.io[0x70] | 0xF8
                } else {
                    0xFF
                }
            }
            0xFF4E | 0xFF50 | 0xFF57..=0xFF67 | 0xFF6D..=0xFF6F | 0xFF71 | 0xFF78..=0xFF7F => 0xFF,
            0xFF40..=0xFF7F => self.io[(addr - 0xFF00) as usize],
            0xFF80..=0xFFFE => self.hram[(addr - 0xFF80) as usize],
            0xFFFF => self.ie,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x7FFF => self.cart.write(addr, value),
            0x8000..=0x9FFF => {
                if !self.ppu.vram_write_locked() {
                    let off = self.vram_offset(addr);
                    self.vram[off] = value;
                }
            }
            0xA000..=0xBFFF => self.cart.write_ram(addr, value),
            0xC000..=0xDFFF => {
                let off = self.wram_offset(addr);
                self.wram[off] = value;
            }
            0xE000..=0xFDFF => {
                let off = self.wram_offset(addr);
                self.wram[off] = value;
            }
            0xFE00..=0xFE9F if self.dma_active() || self.ppu.oam_write_locked() => {}
            0xFE00..=0xFE9F => self.oam[(addr - 0xFE00) as usize] = value,
            0xFEA0..=0xFEFF => {}
            0xFF00 => self.io[0x00] = value | 0xC0,
            0xFF01 => self.io[0x01] = value,
            0xFF02 => {
                // Bit 7 starts a transfer; bit 0 selects the internal clock,
                // which is DIV's 8192 Hz edge (bit 1 picks the CGB's 262144
                // Hz clock). With no link partner an external clock never
                // arrives and the transfer waits forever.
                self.io[0x02] = value | if self.is_cgb { 0x7C } else { 0x7E };
                if value & 0x80 != 0 {
                    self.serial_bits = 0;
                    self.serial_out = self.io[0x01];
                    // Edges that already happened (a DIV reset in this very
                    // cycle, say) do not shift the new transfer.
                    self.timer.take_serial_edges(false);
                }
            }
            0xFF04 => {
                self.io[0x04] = 0;
                self.timer.on_div_write(&mut self.io);
            }
            0xFF05 => self.timer.write_tima(&mut self.io, value),
            0xFF06 => self.timer.write_tma(&mut self.io, value),
            0xFF07 => self.timer.write_tac(&mut self.io, value),
            0xFF0F => self.io[0x0F] = value | 0xE0,
            0xFF10..=0xFF3F => {
                let io = &mut self.io;
                self.apu.write(addr, value, io);
            }
            0xFF46 => self.dma(value),
            0xFF44 => { /* LY is read-only on real hardware; writes ignored */ }
            0xFF4C..=0xFF7F if !self.is_cgb => {}
            0xFF4D => self.io[0x4D] = value & 0x01,
            0xFF4F => self.io[0x4F] = value & 0x01,
            0xFF51..=0xFF54 => {
                if self.ppu.cgb {
                    self.io[(addr - 0xFF00) as usize] = value;
                    self.hdma_write_reg(addr, value);
                }
            }
            0xFF55 => {
                if self.ppu.cgb {
                    self.hdma_start(value);
                }
            }
            0xFF68 => self.io[0x68] = value,
            0xFF69 => self.ppu.write_bg_pal(value, &mut self.io),
            0xFF6A => self.io[0x6A] = value,
            0xFF6B => self.ppu.write_obj_pal(value, &mut self.io),
            0xFF70 => {
                if self.ppu.cgb {
                    self.io[0x70] = value & 0x07;
                }
            }
            0xFF47..=0xFF49 => {
                self.ppu.write_dmg_palette(addr, value, &mut self.io);
            }
            0xFF40..=0xFF4B => self.io[(addr - 0xFF00) as usize] = value,
            0xFF4C..=0xFF7F => self.io[(addr - 0xFF00) as usize] = value,
            0xFF80..=0xFFFE => self.hram[(addr - 0xFF80) as usize] = value,
            0xFFFF => self.ie = value,
            _ => {}
        }
    }

    fn dma(&mut self, value: u8) {
        self.io[0x46] = value;
        // The engine copies $A0 bytes from the source page to OAM, one per
        // M-cycle, after a one-cycle warm-up. The CPU keeps running; only
        // OAM (and the bus the engine reads from) is affected.
        self.dma_restarting = self.dma_active() && self.dma_next != 0xA0;
        self.dma_source = (value as u16) << 8;
        self.dma_next = DMA_WARMUP;
        self.dma_phase = 0;
    }

    /// One M-cycle of the OAM DMA engine.
    fn dma_cycle(&mut self) {
        match self.dma_next {
            DMA_IDLE => {}
            DMA_WARMUP => self.dma_next = 0,
            0xA0 => {
                self.dma_next = DMA_IDLE;
                self.dma_restarting = false;
            }
            n => {
                let src = self.dma_source.wrapping_add(n as u16);
                self.oam[n as usize] = self.read_transfer(src);
                self.dma_next = n + 1;
            }
        }
    }

    /// A read on behalf of the DMA engine. Above $DFFF the DMG sees the work
    /// RAM mirror; the CGB reads $FF there.
    fn read_transfer(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x7FFF => self.cart.read(addr),
            0x8000..=0x9FFF => {
                let bank = (self.io[0x4F] as usize & 1) * 0x2000;
                self.vram[bank + addr as usize - 0x8000]
            }
            0xA000..=0xBFFF => self.cart.read_ram(addr),
            0xC000..=0xDFFF => self.wram[self.wram_offset(addr)],
            _ if self.is_cgb => 0xFF,
            _ => self.wram[self.wram_offset(addr & !0x2000)],
        }
    }

    /// Latch an HDMA address register write into the live source/destination
    /// pointers. The low nibble is always ignored; source addresses at $E000
    /// and above alias to $F000-$FFFF.
    fn hdma_write_reg(&mut self, addr: u16, value: u8) {
        match addr {
            0xFF51 => {
                self.hdma_src = (self.hdma_src & 0x00F0) | ((value as usize) << 8);
                if self.hdma_src >= 0xE000 {
                    self.hdma_src |= 0xF000;
                }
            }
            0xFF52 => self.hdma_src = (self.hdma_src & 0xFF00) | ((value & 0xF0) as usize),
            0xFF53 => self.hdma_dst = (self.hdma_dst & 0x00F0) | ((value as usize) << 8),
            0xFF54 => self.hdma_dst = (self.hdma_dst & 0xFF00) | ((value & 0xF0) as usize),
            _ => {}
        }
    }

    /// Start, pause or resume an HDMA transfer (write to 0xFF55).
    ///
    /// Bit 7 clear starts a general-purpose transfer (or pauses a pending
    /// HBlank transfer, keeping the newly written block count). Bit 7 set arms
    /// an HBlank transfer; if the PPU is currently in mode 0 (or the LCD is
    /// off, which also reports mode 0), one block is copied immediately.
    fn hdma_start(&mut self, value: u8) {
        self.io[0x55] = value;
        self.hdma_len = ((value & 0x7F) as u16 + 1) * 16;
        if value & 0x80 == 0 {
            if self.hdma_hblank {
                self.hdma_hblank = false;
                self.hdma_active = false;
                return;
            }
            self.hdma_hblank = false;
            self.hdma_active = true;
            self.hdma_run();
        } else {
            self.hdma_active = false;
            self.hdma_hblank = true;
            if self.io[0x41] & 3 == 0 {
                self.hdma_active = true;
                self.hdma_run();
                self.hdma_done_this_hblank = true;
            } else {
                self.hdma_done_this_hblank = false;
            }
        }
    }

    /// Run the active transfer to completion (GDMA) or until one block has
    /// been copied (HBlank DMA, which then waits for the next HBlank).
    fn hdma_run(&mut self) {
        while self.hdma_active {
            self.hdma_copy_block();
        }
    }

    fn hdma_copy_block(&mut self) {
        for _ in 0..16 {
            let src = self.hdma_src as u16;
            let byte = if src < 0x8000 || (src & 0xE000) == 0xA000 || (src & 0xE000) == 0xC000 {
                self.read_transfer(src)
            } else {
                0xFF
            };
            let off = self.hdma_dst & 0x1FFF;
            self.vram[off] = byte;
            self.hdma_src = self.hdma_src.wrapping_add(1) & 0xFFFF;
            self.hdma_dst = self.hdma_dst.wrapping_add(1) & 0xFFFF;
        }
        self.hdma_len = self.hdma_len.saturating_sub(16);
        if self.hdma_len == 0 || self.hdma_dst == 0 {
            self.hdma_len = 0;
            self.hdma_active = false;
            self.hdma_hblank = false;
        } else if self.hdma_hblank {
            self.hdma_active = false;
        }
    }

    fn hdma_step(&mut self) {
        if !self.hdma_hblank {
            self.hdma_done_this_hblank = false;
            return;
        }
        if self.ppu.mode != 0 {
            self.hdma_done_this_hblank = false;
            return;
        }
        if self.hdma_done_this_hblank || self.hdma_active {
            return;
        }
        self.hdma_done_this_hblank = true;
        self.hdma_active = true;
        self.hdma_run();
    }

    /// Number of master cycles in one full video frame.
    pub fn frame_cycles(&self) -> u32 {
        if self.double_speed {
            140448
        } else {
            70224
        }
    }

    /// Advance the clocked devices by `cycles` T-cycles.
    pub fn step(&mut self, cycles: u32) {
        // OAM DMA runs at the CPU clock: one engine cycle per M-cycle.
        if self.dma_active() {
            self.dma_phase += cycles;
            while self.dma_phase >= 4 {
                self.dma_phase -= 4;
                self.dma_cycle();
            }
        }

        // The LCD, timer, and RTC are clocked at fixed absolute rates, so in
        // double-speed mode they receive half the raw cycles (with carry). The
        // APU keeps the raw clock so its sample rate doubles (8192 -> 16384).
        let mut dev = cycles;
        if self.double_speed {
            self.dev_accum += cycles;
            dev = self.dev_accum / 2;
            self.dev_accum -= dev * 2;
        }

        let Bus {
            timer,
            ppu,
            apu,
            io,
            vram,
            oam,
            ..
        } = self;
        let mut wave_ram = [0u8; 16];
        wave_ram.copy_from_slice(&io[0x30..0x40]);
        timer.step(dev, io);
        // Serial: one bit per internal-clock edge while a transfer with the
        // internal clock runs; with no link partner ones shift in.
        let fast = self.is_cgb && io[0x02] & 0x02 != 0;
        let edges = timer.take_serial_edges(fast);
        if io[0x02] & 0x81 == 0x81 {
            for _ in 0..edges {
                io[0x01] = (io[0x01] << 1) | 1;
                self.serial_bits += 1;
                if self.serial_bits == 8 {
                    self.serial_bits = 0;
                    self.serial_buf.push(self.serial_out);
                    io[0x02] &= !0x80; // transfer complete
                    io[0x0F] |= 0x08; // serial interrupt
                    break;
                }
            }
        }
        self.cart.rtc_tick(dev);
        ppu.step(dev, io, vram, oam);
        apu.step(cycles, io, &wave_ram);
        self.hdma_step();
    }

    pub fn frame(&self) -> &[u8] {
        &self.ppu.frame_buffer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Cartridge;

    fn bus_with_rom() -> Bus {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x00;
        Bus::new(Cartridge::load(&rom).unwrap())
    }

    #[test]
    fn dma_copies_oam_over_160_mcycles() {
        let mut bus = bus_with_rom();
        for i in 0..0xA0 {
            bus.wram[i] = (i % 256) as u8;
        }
        bus.write(0xFF46, 0xC0); // source = 0xC000 (WRAM)
        assert!(bus.dma_active());
        bus.step(644); // warm-up + 160 bytes, one M-cycle each
        assert!(
            bus.dma_active(),
            "OAM stays closed one cycle after the last byte"
        );
        bus.step(4);
        assert!(!bus.dma_active(), "DMA completes after 162 M-cycles");
        for i in 0..0xA0 {
            assert_eq!(bus.oam[i], (i % 256) as u8, "byte {i} transferred");
        }
    }

    #[test]
    fn hdma_copies_one_block_when_lcd_off_and_continues_from_live_pointers() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x143] = 0x80;
        let mut bus = Bus::new_with_model(Cartridge::load(&rom).unwrap(), Model::Cgb);
        bus.io[0x40] = 0;
        bus.io[0x41] = 0;
        for i in 0..64u8 {
            bus.wram[0x100 + i as usize] = i;
        }
        // Source 0xC100, destination 0x8800.
        bus.write(0xFF51, 0xC1);
        bus.write(0xFF52, 0x00);
        bus.write(0xFF53, 0x88);
        bus.write(0xFF54, 0x00);
        // HBlank-mode write with the LCD off copies a single block and leaves
        // the remaining block count paused (4 blocks requested -> 3 left).
        bus.write(0xFF55, 0x83);
        assert_eq!(bus.read(0xFF55), 0x02);
        assert_eq!(&bus.vram[0x800..0x810], &bus.wram[0x100..0x110]);
        assert_eq!(bus.vram[0x810], 0);
        // Writing with bit 7 clear pauses and reloads the block count.
        bus.write(0xFF55, 0x00);
        assert_eq!(bus.read(0xFF55), 0x80);
        // A general-purpose transfer continues from the advanced pointers.
        bus.write(0xFF55, 0x00);
        assert_eq!(bus.read(0xFF55), 0xFF);
        assert_eq!(&bus.vram[0x810..0x820], &bus.wram[0x110..0x120]);
        assert_eq!(bus.vram[0x820], 0);
        bus.write(0xFF55, 0x00);
        assert_eq!(&bus.vram[0x820..0x830], &bus.wram[0x120..0x130]);
    }

    #[test]
    fn serial_transfer_completes_and_interrupts() {
        let mut bus = bus_with_rom();
        bus.io[0x01] = 0x2A;
        bus.io[0x0F] = 0;
        bus.write(0xFF04, 0); // align DIV: the clock is its bit 8 falling
        bus.write(0xFF02, 0x81); // start transfer, internal clock
        bus.step(4095);
        assert_eq!(bus.io[0x0F] & 0x08, 0, "not done yet before 4096 cycles");
        assert_eq!(bus.io[0x01], 0x7F, "seven bits shifted so far");
        bus.step(1);
        assert_ne!(
            bus.io[0x0F] & 0x08,
            0,
            "serial interrupt raised at 4096 cycles"
        );
        assert_eq!(bus.io[0x02] & 0x80, 0, "transfer-complete bit cleared");
        assert_eq!(bus.io[0x01], 0xFF, "SB reflects received byte");
        assert_eq!(bus.serial_buf, vec![0x2A]);
    }

    #[test]
    fn serial_transfer_with_an_external_clock_waits_forever() {
        let mut bus = bus_with_rom();
        bus.io[0x01] = 0xAB;
        bus.write(0xFF02, 0x80); // external clock: nobody is connected
        bus.step(70224 * 2);
        assert_eq!(bus.io[0x02] & 0x80, 0x80, "still in progress");
        assert_eq!(bus.io[0x01], 0xAB);
        assert!(bus.serial_buf.is_empty());
    }
}

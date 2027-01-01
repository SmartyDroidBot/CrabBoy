//! CrabBoy Game Boy Advance emulator core.
//!
//! Platform-agnostic: no GUI/OS/wasm dependencies. Frontends interact with the
//! system through [`gba::Gba`], which implements [`emu_core::System`].

pub mod apu;
pub mod bios;
pub mod bus;
pub mod cpu;
pub mod dma;
pub mod eeprom;
pub mod gba;
pub mod io;
pub mod ppu;
pub mod rtc;
pub mod save;
pub mod state;
pub mod timer;

pub use apu::Apu;
pub use bus::Bus;
pub use cpu::Cpu;
pub use gba::Gba;
pub use ppu::Ppu;

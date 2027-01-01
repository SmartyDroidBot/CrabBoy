//! CrabBoy core framework.
//!
//! This crate defines the traits and shared types that let every console core
//! (GB, GBA and the 3DS) present a uniform, platform-agnostic interface to
//! frontends. It has **no** GUI/OS/wasm dependencies so it compiles unchanged
//! for `wasm32-unknown-unknown`.
//!
//! The frontend contract is [`System`]: a frontend holds a `Box<dyn System>`
//! and drives it through that trait. The remaining modules hold the shared
//! value types that trait exposes: [`Frame`] for video, [`AudioBuffer`] for
//! audio, [`Button`] for input and [`Screen`] for display dimensions.
//! Platform services (audio output, video presentation, persistence) are
//! provided by the frontend, which polls the system instead of receiving
//! push callbacks.

pub mod audio;
pub mod gpu;
pub mod input;
pub mod layout;
pub mod mem;
pub mod state;
pub mod storage;
pub mod system;
pub mod video;

pub use audio::{AudioBuffer, Sample};
pub use input::{Axis, Button, Motion};
pub use layout::Layout;
pub use mem::Mem;
pub use storage::{Storage, StorageError, Window};
pub use system::System;
pub use video::{Frame, DMG_PALETTE};

/// The native resolution of a console's framebuffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
}

impl Screen {
    pub const fn new(width: u16, height: u16) -> Self {
        Screen { width, height }
    }
}

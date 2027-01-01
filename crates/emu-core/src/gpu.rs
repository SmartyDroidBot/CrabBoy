//! Backend-agnostic GPU hand-off between cores and platform renderers.
//!
//! Cores remain the only owners of emulated memory and of what the hardware
//! would draw; the software renderers in the cores stay the accuracy
//! reference. A platform renderer (for example a `wgpu` backend) consumes a
//! [`GpuFrame`] of decoded [`GpuCommand`]s and pulls the bytes it needs from
//! the core through [`GpuSource`]. Nothing in this module knows about a
//! graphics API, a window system or the host.

/// Pixel layout of a display target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelFormat {
    /// 32-bit RGBA with 8 bits per channel.
    Rgba8,
    /// 24-bit RGB.
    Rgb8,
    /// 16-bit RGB with 5-6-5 bits.
    Rgb565,
    /// 16-bit RGB with 5-5-5-1 bits.
    Rgb5A1,
    /// 16-bit RGBA with 4 bits per channel.
    Rgba4,
}

impl PixelFormat {
    /// Bytes per pixel.
    pub fn bytes_per_pixel(self) -> u32 {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Rgb565 | PixelFormat::Rgb5A1 | PixelFormat::Rgba4 => 2,
        }
    }
}

/// A byte range in guest physical memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GuestSpan {
    pub address: u32,
    pub len: u32,
}

impl GuestSpan {
    pub const fn new(address: u32, len: u32) -> Self {
        GuestSpan { address, len }
    }
}

/// Description of one rendered display surface in guest memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    pub span: GuestSpan,
    pub width: u16,
    pub height: u16,
    /// Row pitch in bytes.
    pub stride: u32,
    pub format: PixelFormat,
}

/// One draw call, decoded far enough for any renderer to interpret.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DrawCall {
    /// Display target slot (the 3DS has top and bottom).
    pub target: u8,
    /// Vertices to draw.
    pub vertex_count: u32,
    /// Guest memory holding the vertex data.
    pub vertices: GuestSpan,
    /// Backend-neutral key of the pipeline state; the owning core defines how
    /// it is derived from its hardware registers.
    pub pipeline: u64,
}

/// Decoded GPU work for one emulated frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum GpuCommand {
    /// Fill a target with a constant colour.
    Clear { target: u8, colour: [u8; 4] },
    /// Rasterise one draw call.
    Draw(DrawCall),
    /// Present the displays to the frontend.
    Present { top: Target, bottom: Option<Target> },
    /// End of the frame's work.
    Finish,
}

/// All GPU commands produced for one frame.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct GpuFrame {
    pub commands: Vec<GpuCommand>,
}

/// The core's side of the hand-off.
pub trait GpuSource {
    /// Take the commands accumulated since the previous call, if any.
    fn take_frame(&mut self) -> Option<GpuFrame>;

    /// Copy `out.len()` bytes of guest physical memory starting at `address`
    /// into `out`. Returns `false` when any byte is outside emulated memory.
    fn copy_memory(&self, address: u32, out: &mut [u8]) -> bool;
}

/// What a platform renderer implements. It must not mutate core state.
pub trait Renderer {
    type Error: std::fmt::Display;

    /// Consume one frame of decoded GPU work.
    fn render(&mut self, frame: &GpuFrame, source: &dyn GpuSource) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory(Vec<u8>);

    impl GpuSource for Memory {
        fn take_frame(&mut self) -> Option<GpuFrame> {
            Some(GpuFrame {
                commands: vec![GpuCommand::Finish],
            })
        }
        fn copy_memory(&self, address: u32, out: &mut [u8]) -> bool {
            let start = address as usize;
            let Some(src) = self.0.get(start..start + out.len()) else {
                return false;
            };
            out.copy_from_slice(src);
            true
        }
    }

    struct CountingRenderer {
        commands: usize,
        bytes: usize,
    }

    impl Renderer for CountingRenderer {
        type Error = String;

        fn render(&mut self, frame: &GpuFrame, source: &dyn GpuSource) -> Result<(), String> {
            let mut pixel = [0u8; 4];
            if !source.copy_memory(0, &mut pixel) {
                return Err("copy failed".to_string());
            }
            self.bytes += pixel.len();
            self.commands += frame.commands.len();
            Ok(())
        }
    }

    #[test]
    fn renderer_consumes_a_frame_and_copies_guest_memory() {
        let mut source = Memory(vec![1, 2, 3, 4]);
        let frame = source.take_frame().unwrap();
        let mut renderer = CountingRenderer {
            commands: 0,
            bytes: 0,
        };
        renderer.render(&frame, &source).unwrap();
        assert_eq!(renderer.commands, 1);
        assert_eq!(renderer.bytes, 4);
    }

    #[test]
    fn copy_memory_refuses_out_of_range_reads() {
        let source = Memory(vec![0; 4]);
        let mut out = [0u8; 8];
        assert!(!source.copy_memory(0, &mut out));
        assert!(!source.copy_memory(u32::MAX, &mut out));
    }

    #[test]
    fn pixel_formats_report_their_width() {
        assert_eq!(PixelFormat::Rgba8.bytes_per_pixel(), 4);
        assert_eq!(PixelFormat::Rgb8.bytes_per_pixel(), 3);
        assert_eq!(PixelFormat::Rgb565.bytes_per_pixel(), 2);
        assert_eq!(PixelFormat::Rgb5A1.bytes_per_pixel(), 2);
        assert_eq!(PixelFormat::Rgba4.bytes_per_pixel(), 2);
    }
}

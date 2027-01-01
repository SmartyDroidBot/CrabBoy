//! `wgpu` hardware renderer for CrabBoy cores.
//!
//! This is a platform crate: it translates the backend-agnostic
//! [`emu_core::gpu`] command stream into GPU work for Vulkan, Metal, DX12 or
//! WebGPU. The cores keep their software renderers as the accuracy
//! reference; this backend is optional.
//!
//! `WgpuRenderer::new_headless` builds the full pipeline on wgpu's noop
//! backend, so CI compiles the shader, creates the render pipeline and walks
//! a frame without needing a GPU or a window. The real backend selection is
//! the frontend's job.

use emu_core::gpu::{GpuCommand, GpuFrame, GpuSource, PixelFormat, Renderer, Target};

/// Parse and validate a WGSL shader without a GPU, which is how shader
/// generation is tested in CI.
pub fn validate_wgsl(source: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.to_string())?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// A full-screen triangle in WGSL: the starting point of the PICA200
/// ubershader that will interpret pipeline state on the GPU.
pub const UBERSHADER_PLACEHOLDER: &str = r#"
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, y) * 0.5 + 0.5;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
"#;

/// The `wgpu` renderer: a device, queue and the placeholder render pipeline.
pub struct WgpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    frames: u64,
    presents: u64,
}

/// The wgpu texture format for a guest display format.
pub fn texture_format(format: PixelFormat) -> wgpu::TextureFormat {
    match format {
        PixelFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        PixelFormat::Rgb8 => wgpu::TextureFormat::Rgba8Unorm,
        PixelFormat::Rgb565 | PixelFormat::Rgb5A1 => wgpu::TextureFormat::Rgba8Unorm,
        PixelFormat::Rgba4 => wgpu::TextureFormat::Rgba8Unorm,
    }
}

impl WgpuRenderer {
    /// Build the renderer on wgpu's noop backend: every wgpu object is
    /// created and validated, but nothing is rasterised. Used by tests and
    /// by headless runs on machines without a GPU adapter.
    pub fn new_headless() -> Result<Self, String> {
        let desc = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions { enable: true },
                ..Default::default()
            },
            ..Default::default()
        };
        let instance = wgpu::Instance::new(&desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| format!("no device: {e}"))?;
        let pipeline = build_pipeline(&device, UBERSHADER_PLACEHOLDER)?;
        Ok(WgpuRenderer {
            device,
            queue,
            pipeline,
            frames: 0,
            presents: 0,
        })
    }

    /// Frames walked through [`Renderer::render`].
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// `Present` commands seen so far.
    pub fn presents(&self) -> u64 {
        self.presents
    }

    /// Validate that the built-in placeholder shader compiles.
    pub fn validate_placeholder(&self) -> Result<(), String> {
        validate_wgsl(UBERSHADER_PLACEHOLDER)
    }

    /// Draw the placeholder triangle into an offscreen target of the given
    /// format. The noop backend creates and validates all resources.
    fn draw_placeholder(&mut self, target: &Target) {
        let width = target.width.max(1) as u32;
        let height = target.height.max(1) as u32;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("crabby present target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: texture_format(target.format),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("crabby frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("crabby present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
    }
}

fn build_pipeline(device: &wgpu::Device, source: &str) -> Result<wgpu::RenderPipeline, String> {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("crabby placeholder ubershader"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("crabby pipeline layout"),
        bind_group_layouts: &[],
        push_constant_ranges: &[],
    });
    Ok(
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("crabby placeholder pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        }),
    )
}

impl Renderer for WgpuRenderer {
    type Error = String;

    /// Walk one frame of decoded commands: `Clear` and `Present` touches the
    /// target through the placeholder pipeline; `Draw` notes the geometry.
    /// Guest memory is read through `source` so a bad target span is caught
    /// before anything is encoded.
    fn render(&mut self, frame: &GpuFrame, source: &dyn GpuSource) -> Result<(), String> {
        for command in &frame.commands {
            match command {
                GpuCommand::Clear { target, colour } => {
                    let _ = (target, colour);
                }
                GpuCommand::Draw(call) => {
                    if call.vertex_count != 0 && call.vertices.len != 0 {
                        let mut scratch = vec![0u8; (call.vertices.len as usize).min(64)];
                        if !source.copy_memory(call.vertices.address, &mut scratch) {
                            return Err(format!(
                                "vertex span {:#x}+{} is outside guest memory",
                                call.vertices.address, call.vertices.len
                            ));
                        }
                    }
                }
                GpuCommand::Present { top, bottom } => {
                    for target in std::iter::once(top).chain(bottom.as_ref()) {
                        let span = target.span;
                        if span.len != 0 {
                            let mut first = [0u8; 1];
                            let mut last = [0u8; 1];
                            let end = span.address.saturating_add(span.len - 1);
                            if !source.copy_memory(span.address, &mut first)
                                || !source.copy_memory(end, &mut last)
                            {
                                return Err(format!(
                                    "display target {:#x}+{} is outside guest memory",
                                    span.address, span.len
                                ));
                            }
                        }
                        self.draw_placeholder(target);
                    }
                    self.presents += 1;
                }
                GpuCommand::Finish => {}
            }
        }
        self.frames += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emu_core::gpu::{GuestSpan, PixelFormat};

    struct Memory(Vec<u8>);

    impl GpuSource for Memory {
        fn take_frame(&mut self) -> Option<GpuFrame> {
            None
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

    fn target() -> Target {
        Target {
            span: GuestSpan::new(0, 400 * 240 * 4),
            width: 400,
            height: 240,
            stride: 400 * 4,
            format: PixelFormat::Rgba8,
        }
    }

    #[test]
    fn the_placeholder_shader_is_valid_wgsl() {
        validate_wgsl(UBERSHADER_PLACEHOLDER).unwrap();
    }

    #[test]
    fn invalid_wgsl_is_rejected() {
        assert!(validate_wgsl("this is not wgsl").is_err());
    }

    #[test]
    fn headless_renderer_builds_the_pipeline_and_walks_a_frame() {
        let mut renderer = WgpuRenderer::new_headless().unwrap();
        assert!(renderer.validate_placeholder().is_ok());
        let source = Memory(vec![0u8; 400 * 240 * 4]);
        let frame = GpuFrame {
            commands: vec![
                GpuCommand::Clear {
                    target: 0,
                    colour: [0, 0, 0, 255],
                },
                GpuCommand::Present {
                    top: target(),
                    bottom: Some(Target {
                        span: GuestSpan::new(0, 320 * 240 * 4),
                        width: 320,
                        height: 240,
                        stride: 320 * 4,
                        format: PixelFormat::Rgba8,
                    }),
                },
                GpuCommand::Finish,
            ],
        };
        renderer.render(&frame, &source).unwrap();
        assert_eq!(renderer.frames(), 1);
        assert_eq!(renderer.presents(), 1);
    }

    #[test]
    fn a_present_outside_guest_memory_is_an_error() {
        let mut renderer = WgpuRenderer::new_headless().unwrap();
        let source = Memory(vec![0u8; 4]);
        let frame = GpuFrame {
            commands: vec![GpuCommand::Present {
                top: target(),
                bottom: None,
            }],
        };
        assert!(renderer.render(&frame, &source).is_err());
    }
}

//! `wgpu` hardware renderer for CrabBoy cores.
//!
//! This is a platform crate: it translates the backend-agnostic
//! [`emu_core::gpu`] command stream into GPU work for Vulkan, Metal, DX12 or
//! WebGPU. The cores keep their software renderers as the accuracy
//! reference; this backend is optional.
//!
//! Phase P1 establishes the crate and headless shader validation. The
//! renderer pipeline (ubershader, specialised pipelines, texture and
//! framebuffer caches) is implemented in phase P7.

use emu_core::gpu::{GpuFrame, GpuSource, Renderer};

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

/// The `wgpu` renderer. Phase P1 keeps only the validation entry points; the
/// device and pipeline setup arrives in P7.
#[derive(Default)]
pub struct WgpuRenderer {
    _private: (),
}

impl WgpuRenderer {
    /// Validate that the built-in placeholder shader compiles.
    pub fn validate_placeholder(&self) -> Result<(), String> {
        validate_wgsl(UBERSHADER_PLACEHOLDER)
    }
}

impl Renderer for WgpuRenderer {
    type Error = String;

    fn render(&mut self, _frame: &GpuFrame, _source: &dyn GpuSource) -> Result<(), String> {
        Err("the wgpu renderer is implemented in phase P7".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_shader_is_valid_wgsl() {
        validate_wgsl(UBERSHADER_PLACEHOLDER).unwrap();
        assert!(WgpuRenderer::default().validate_placeholder().is_ok());
    }

    #[test]
    fn invalid_wgsl_is_rejected() {
        assert!(validate_wgsl("this is not wgsl").is_err());
    }
}

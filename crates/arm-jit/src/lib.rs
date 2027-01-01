//! Cranelift-backed ARM dynamic recompiler for the 3DS cores.
//!
//! The interpreter in `arm-core` is the accuracy reference and the only
//! backend on wasm. This crate is the optional native backend (phase P6):
//! blocks are translated from the same decoded instruction semantics into
//! Cranelift IR and compiled for the host. Phase P1 establishes the crate,
//! the host ISA wiring and a probe that proves the toolchain end to end; the
//! block translator replaces the probe in P6 and must reproduce the
//! interpreter's frame hashes.

#[cfg(target_arch = "wasm32")]
compile_error!("arm-jit cannot be built for wasm32: the interpreter is the only wasm backend");

use cranelift_codegen::ir::{types, AbiParam, InstBuilder};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, Linkage, Module};

/// Whether a native JIT backend is available for this host.
pub const fn supported() -> bool {
    cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
}

/// A compiled module of translated ARM blocks. Phase P1 keeps it minimal:
/// the module is created for the host and can compile and call a probe.
pub struct Jit {
    module: JITModule,
    next_symbol: u32,
}

impl Jit {
    /// Create a JIT module for the host CPU.
    pub fn new() -> Result<Self, String> {
        let mut flags = settings::builder();
        flags
            .set("use_colocated_libcalls", "false")
            .map_err(|e| e.to_string())?;
        flags.set("is_pic", "false").map_err(|e| e.to_string())?;
        let isa_builder = cranelift_native::builder().map_err(|e| e.to_string())?;
        let isa = isa_builder
            .finish(settings::Flags::new(flags))
            .map_err(|e| e.to_string())?;
        let module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
        Ok(Jit {
            module,
            next_symbol: 0,
        })
    }

    /// Compile and call `add(a, b)` through Cranelift, proving the backend
    /// toolchain works on this host.
    pub fn probe_add(&mut self, a: u64, b: u64) -> Result<u64, String> {
        let mut sig = self.module.make_signature();
        sig.params
            .extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
        sig.returns.push(AbiParam::new(types::I64));
        let name = format!("probe_add_{}", self.next_symbol);
        self.next_symbol += 1;
        let id = self
            .module
            .declare_function(&name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;

        let mut ctx = self.module.make_context();
        ctx.func.signature = sig;
        let mut builder_ctx = FunctionBuilderContext::new();
        {
            let mut builder = FunctionBuilder::new(&mut ctx.func, &mut builder_ctx);
            let block = builder.create_block();
            builder.append_block_params_for_function_params(block);
            builder.switch_to_block(block);
            builder.seal_block(block);
            let x = builder.block_params(block)[0];
            let y = builder.block_params(block)[1];
            let sum = builder.ins().iadd(x, y);
            builder.ins().return_(&[sum]);
            builder.finalize();
        }

        self.module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        self.module.clear_context(&mut ctx);
        self.module
            .finalize_definitions()
            .map_err(|e| e.to_string())?;

        let code = self.module.get_finalized_function(id);
        // SAFETY: the signature declared above is `fn(u64, u64) -> u64`.
        let f: fn(u64, u64) -> u64 = unsafe { std::mem::transmute(code) };
        Ok(f(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_support_matches_the_target() {
        assert_eq!(
            supported(),
            cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
        );
    }

    #[test]
    fn cranelift_compiles_and_runs_a_probe_on_this_host() {
        let mut jit = Jit::new().expect("host ISA is supported");
        assert_eq!(jit.probe_add(2, 40).unwrap(), 42);
        assert_eq!(jit.probe_add(u64::MAX, 1).unwrap(), 0);
    }
}

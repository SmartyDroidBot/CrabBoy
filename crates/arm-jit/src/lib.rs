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

use cranelift_codegen::ir::{condcodes::IntCC, types, AbiParam, InstBuilder, MemFlags, Value};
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

/// A compiled straight-line ARM ALU block. It reads and writes a register
/// file `[u32; 16]` and the CPSR packed next to it (offset 64).
pub struct Block {
    id: cranelift_module::FuncId,
}

/// The supported ARM data-processing immediate opcodes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Alu {
    And,
    Eor,
    Sub,
    Add,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Mvn,
}

impl Alu {
    fn from_opcode(opcode: u32) -> Option<Self> {
        Some(match opcode {
            0 => Alu::And,
            1 => Alu::Eor,
            2 => Alu::Sub,
            4 => Alu::Add,
            10 => Alu::Cmp,
            11 => Alu::Cmn,
            12 => Alu::Orr,
            13 => Alu::Mov,
            15 => Alu::Mvn,
            _ => return None,
        })
    }

    fn writes_rd(self) -> bool {
        !matches!(self, Alu::Cmp | Alu::Cmn)
    }

    fn uses_rn(self) -> bool {
        !matches!(self, Alu::Mov | Alu::Mvn)
    }

    fn arithmetic(self) -> bool {
        matches!(self, Alu::Sub | Alu::Add | Alu::Cmp | Alu::Cmn)
    }
}

/// One decoded ARM data-processing immediate instruction (condition AL).
struct Decoded {
    alu: Alu,
    set_flags: bool,
    rn: usize,
    rd: usize,
    imm: u32,
    rotate: u32,
}

fn decode_alu(word: u32) -> Option<Decoded> {
    if word >> 28 != 0xE || (word >> 25) & 7 != 1 {
        return None;
    }
    let alu = Alu::from_opcode((word >> 21) & 0xF)?;
    let s_bit = word & (1 << 20) != 0;
    // CMP and CMN are only valid with the S bit set; with it clear the
    // encoding belongs to the miscellaneous space.
    if !alu.writes_rd() && !s_bit {
        return None;
    }
    let rn = ((word >> 16) & 0xF) as usize;
    let rd = ((word >> 12) & 0xF) as usize;
    if rd == 15 || (alu.uses_rn() && rn == 15) {
        return None;
    }
    let rotate = ((word >> 8) & 0xF) * 2;
    let imm = (word & 0xFF).rotate_right(rotate);
    let set_flags = s_bit || !alu.writes_rd();
    Some(Decoded {
        alu,
        set_flags,
        rn,
        rd,
        imm,
        rotate,
    })
}

fn load_reg(b: &mut FunctionBuilder, ptr: Value, r: usize) -> Value {
    b.ins()
        .load(types::I32, MemFlags::trusted(), ptr, (r * 4) as i32)
}

fn store_reg(b: &mut FunctionBuilder, ptr: Value, r: usize, value: Value) {
    b.ins()
        .store(MemFlags::trusted(), value, ptr, (r * 4) as i32);
}

fn bool32(b: &mut FunctionBuilder, flag: Value) -> Value {
    b.ins().uextend(types::I32, flag)
}

/// Set the top four CPSR bits from 0/1 values.
fn write_flags(
    b: &mut FunctionBuilder,
    ptr: Value,
    old: Value,
    n: Value,
    z: Value,
    c: Value,
    v: Value,
) {
    let mask = b.ins().iconst(types::I32, 0x0FFF_FFFF);
    let kept = b.ins().band(old, mask);
    let n = b.ins().ishl_imm(n, 31);
    let z = b.ins().ishl_imm(z, 30);
    let c = b.ins().ishl_imm(c, 29);
    let v = b.ins().ishl_imm(v, 28);
    let flags = b.ins().bor(n, z);
    let flags = b.ins().bor(flags, c);
    let flags = b.ins().bor(flags, v);
    let cpsr = b.ins().bor(kept, flags);
    b.ins().store(MemFlags::trusted(), cpsr, ptr, 64);
}

impl Jit {
    /// Translate a straight-line ARM block made of data-processing
    /// immediate instructions (condition AL, no PC operands): AND, EOR, SUB,
    /// ADD, CMP, CMN, ORR, MOV, MVN, with or without the S flag. Returns
    /// `Ok(None)` when any instruction is outside that subset, in which case
    /// the interpreter must run the block. Flag and result semantics follow
    /// `arm-core`'s interpreter, which the differential tests check.
    pub fn compile_arm_alu(&mut self, words: &[u32]) -> Result<Option<Block>, String> {
        let Some(decoded) = words
            .iter()
            .map(|&w| decode_alu(w))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        if decoded.is_empty() {
            return Ok(None);
        }
        let mut sig = self.module.make_signature();
        sig.params.push(AbiParam::new(types::I64));
        let name = format!("arm_alu_{}", self.next_symbol);
        self.next_symbol += 1;
        let id = self
            .module
            .declare_function(&name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx = self.module.make_context();
        ctx.func.signature = sig;
        let mut builder_ctx = FunctionBuilderContext::new();
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut builder_ctx);
            let entry = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            b.seal_block(entry);
            let ptr = b.block_params(entry)[0];
            let zero = b.ins().iconst(types::I32, 0);
            for d in &decoded {
                let a = load_reg(&mut b, ptr, d.rn);
                let imm = b.ins().iconst(types::I32, d.imm as i64);
                let (result, carry, overflow) = match d.alu {
                    Alu::And => (b.ins().band(a, imm), None, None),
                    Alu::Eor => (b.ins().bxor(a, imm), None, None),
                    Alu::Orr => (b.ins().bor(a, imm), None, None),
                    Alu::Mov => (imm, None, None),
                    Alu::Mvn => (b.ins().bnot(imm), None, None),
                    Alu::Add | Alu::Cmn => {
                        let (r, c) = b.ins().uadd_overflow(a, imm);
                        let (_, v) = b.ins().sadd_overflow(a, imm);
                        (r, Some(bool32(&mut b, c)), Some(bool32(&mut b, v)))
                    }
                    Alu::Sub | Alu::Cmp => {
                        let (r, _) = b.ins().usub_overflow(a, imm);
                        let (_, v) = b.ins().ssub_overflow(a, imm);
                        let c = b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, a, imm);
                        (r, Some(bool32(&mut b, c)), Some(bool32(&mut b, v)))
                    }
                };
                if d.alu.writes_rd() {
                    store_reg(&mut b, ptr, d.rd, result);
                }
                if d.set_flags {
                    let old = b.ins().load(types::I32, MemFlags::trusted(), ptr, 64);
                    let n_flag = b.ins().icmp(IntCC::SignedLessThan, result, zero);
                    let n = bool32(&mut b, n_flag);
                    let z_flag = b.ins().icmp(IntCC::Equal, result, zero);
                    let z = bool32(&mut b, z_flag);
                    let (c, v) = if d.alu.arithmetic() {
                        (carry.unwrap(), overflow.unwrap())
                    } else {
                        let c = if d.rotate == 0 {
                            let bit = b.ins().ushr_imm(old, 29);
                            let one = b.ins().iconst(types::I32, 1);
                            b.ins().band(bit, one)
                        } else {
                            b.ins().iconst(types::I32, (d.imm >> 31) as i64)
                        };
                        let bit = b.ins().ushr_imm(old, 28);
                        let one = b.ins().iconst(types::I32, 1);
                        let v = b.ins().band(bit, one);
                        (c, v)
                    };
                    write_flags(&mut b, ptr, old, n, z, c, v);
                }
            }
            b.ins().return_(&[]);
            b.finalize();
        }
        self.module
            .define_function(id, &mut ctx)
            .map_err(|e| e.to_string())?;
        self.module.clear_context(&mut ctx);
        self.module
            .finalize_definitions()
            .map_err(|e| e.to_string())?;
        Ok(Some(Block { id }))
    }

    /// Run a compiled block on `regs` and `cpsr`.
    pub fn run(&mut self, block: &Block, regs: &mut [u32; 16], cpsr: &mut u32) {
        let mut state = [0u32; 17];
        state[..16].copy_from_slice(regs);
        state[16] = *cpsr;
        let code = self.module.get_finalized_function(block.id);
        // SAFETY: the compiled function takes a pointer to 17 u32 words.
        let f: extern "C" fn(*mut u32) = unsafe { std::mem::transmute(code) };
        f(state.as_mut_ptr());
        regs.copy_from_slice(&state[..16]);
        *cpsr = state[16];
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

    mod differential {
        use super::*;
        use arm_core::{mode, Abort, Arch, Bus, CpEffect, CpReg, Cpu};

        struct Flat(Vec<u8>);

        impl Flat {
            fn new() -> Self {
                Flat(vec![0; 0x4000])
            }
            fn at(addr: u32) -> usize {
                addr as usize & 0x3FFF
            }
            fn word(&self, addr: u32) -> u32 {
                let i = Self::at(addr);
                u32::from_le_bytes(self.0[i..i + 4].try_into().unwrap())
            }
            fn set_word(&mut self, addr: u32, v: u32) {
                let i = Self::at(addr);
                self.0[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
        }

        impl Bus for Flat {
            fn fetch16(&mut self, addr: u32, _: bool) -> Result<u16, Abort> {
                let i = Self::at(addr);
                Ok(u16::from_le_bytes([self.0[i], self.0[i + 1]]))
            }
            fn fetch32(&mut self, addr: u32, _: bool) -> Result<u32, Abort> {
                Ok(self.word(addr))
            }
            fn read8(&mut self, addr: u32, _: bool) -> Result<u8, Abort> {
                Ok(self.0[Self::at(addr)])
            }
            fn read16(&mut self, addr: u32, _: bool) -> Result<u16, Abort> {
                let i = Self::at(addr);
                Ok(u16::from_le_bytes([self.0[i], self.0[i + 1]]))
            }
            fn read32(&mut self, addr: u32, _: bool) -> Result<u32, Abort> {
                Ok(self.word(addr))
            }
            fn write8(&mut self, addr: u32, v: u8, _: bool) -> Result<(), Abort> {
                self.0[Self::at(addr)] = v;
                Ok(())
            }
            fn write16(&mut self, addr: u32, v: u16, _: bool) -> Result<(), Abort> {
                let i = Self::at(addr);
                self.0[i..i + 2].copy_from_slice(&v.to_le_bytes());
                Ok(())
            }
            fn write32(&mut self, addr: u32, v: u32, _: bool) -> Result<(), Abort> {
                self.set_word(addr, v);
                Ok(())
            }
            fn coproc_read(&mut self, _: CpReg, _: bool) -> Option<u32> {
                None
            }
            fn coproc_write(&mut self, _: CpReg, _: u32, _: bool) -> Option<CpEffect> {
                None
            }
            fn high_vectors(&self) -> bool {
                false
            }
            fn unaligned_access(&self) -> bool {
                false
            }
            fn vfp_access(&self, _: bool) -> bool {
                false
            }
            fn hle(&self) -> bool {
                false
            }
        }

        const BASE: u32 = 0x1000;
        const OPS: [u32; 9] = [0, 1, 2, 4, 10, 11, 12, 13, 15];

        fn encode_alu(rng: &mut u64) -> u32 {
            let mut next = || {
                *rng ^= *rng << 13;
                *rng ^= *rng >> 7;
                *rng ^= *rng << 17;
                *rng
            };
            let op = OPS[(next() as usize) % OPS.len()];
            let s = if op == 10 || op == 11 {
                1
            } else {
                (next() & 1) as u32
            };
            let rn = (next() % 13) as u32;
            let rd = (next() % 13) as u32;
            let imm8 = next() as u32 & 0xFF;
            let rotate = ((next() % 16) as u32) * 2;
            (0xE << 28)
                | (1 << 25)
                | (op << 21)
                | (s << 20)
                | (rn << 16)
                | (rd << 12)
                | ((rotate / 2) << 8)
                | imm8
        }

        #[test]
        fn translated_alu_blocks_match_the_interpreter() {
            let mut jit = Jit::new().expect("host ISA is supported");
            let mut rng = 0x9E37_79B9_7F4A_7C15u64;
            for case in 0..300 {
                let mut words = Vec::with_capacity(8);
                for _ in 0..8 {
                    words.push(encode_alu(&mut rng));
                }
                let mut init_regs = [0u32; 16];
                for (i, r) in init_regs.iter_mut().enumerate() {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    *r = if i == 15 { BASE + 8 + 32 } else { rng as u32 };
                }
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                let init_cpsr = mode::SYS | ((rng as u32) & 0xF000_0000);

                // Interpreter.
                let mut bus = Flat::new();
                for (i, &w) in words.iter().enumerate() {
                    bus.set_word(BASE + i as u32 * 4, w);
                }
                let mut cpu = Cpu::new(Arch::V6k, &bus);
                cpu.set_cpsr(init_cpsr);
                for (r, &value) in init_regs.iter().enumerate().take(13) {
                    cpu.set_reg(r, value);
                }
                cpu.set_reg(15, BASE);
                for _ in 0..words.len() {
                    cpu.step(&mut bus);
                }
                let mut expected_regs = [0u32; 16];
                for (r, slot) in expected_regs.iter_mut().enumerate().take(13) {
                    *slot = cpu.reg(r);
                }
                let expected_cpsr = cpu.cpsr();

                // JIT.
                let block = jit
                    .compile_arm_alu(&words)
                    .unwrap()
                    .expect("the generated words are in the ALU subset");
                let mut regs = init_regs;
                let mut cpsr = init_cpsr;
                jit.run(&block, &mut regs, &mut cpsr);

                for r in 0..13 {
                    assert_eq!(
                        regs[r], expected_regs[r],
                        "case {case} r{r} after {words:08x?}"
                    );
                }
                assert_eq!(cpsr, expected_cpsr, "case {case} cpsr after {words:08x?}");
            }
        }

        #[test]
        fn unsupported_instructions_are_left_to_the_interpreter() {
            let mut jit = Jit::new().unwrap();
            // ldr r0, [r1] is a single-data-transfer instruction.
            assert!(jit.compile_arm_alu(&[0xE591_0000]).unwrap().is_none());
            // A conditional instruction (condition NE) is outside the subset.
            assert!(jit.compile_arm_alu(&[0x13A0_0001]).unwrap().is_none());
            assert!(jit.compile_arm_alu(&[]).unwrap().is_none());
        }
    }
}

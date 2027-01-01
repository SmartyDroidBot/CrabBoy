//! Throughput of the ARM and Thumb interpreters on hot loops. The numbers are
//! the baseline the `jit` feature is measured against (phase P6).

use arm_core::{mode, Abort, Arch, Bus, CpEffect, CpReg, Cpu};
use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use std::hint::black_box;

struct Flat(Vec<u8>);

impl Flat {
    fn new() -> Self {
        Flat(vec![0; 0x1_0000])
    }
    fn at(addr: u32) -> usize {
        addr as usize & 0xFFFF
    }
    fn word(&self, addr: u32) -> u32 {
        let i = Self::at(addr);
        u32::from_le_bytes(self.0[i..i + 4].try_into().unwrap())
    }
    fn set_word(&mut self, addr: u32, v: u32) {
        let i = Self::at(addr);
        self.0[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn set_half(&mut self, addr: u32, v: u16) {
        let i = Self::at(addr);
        self.0[i..i + 2].copy_from_slice(&v.to_le_bytes());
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
    fn write8(&mut self, addr: u32, value: u8, _: bool) -> Result<(), Abort> {
        self.0[Self::at(addr)] = value;
        Ok(())
    }
    fn write16(&mut self, addr: u32, value: u16, _: bool) -> Result<(), Abort> {
        self.set_half(addr, value);
        Ok(())
    }
    fn write32(&mut self, addr: u32, value: u32, _: bool) -> Result<(), Abort> {
        self.set_word(addr, value);
        Ok(())
    }
    fn coproc_read(&mut self, reg: CpReg, _: bool) -> Option<u32> {
        (reg.cp == 15 && reg.crn == 1).then_some(0x0000_0078)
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
        true
    }
    fn hle(&self) -> bool {
        false
    }
}

const BASE: u32 = 0x1000;

fn arm_cpu(program: &[u32]) -> (Cpu, Flat) {
    let mut bus = Flat::new();
    for (i, w) in program.iter().enumerate() {
        bus.set_word(BASE + i as u32 * 4, *w);
    }
    let mut cpu = Cpu::new(Arch::V5te, &bus);
    cpu.set_cpsr(mode::SYS);
    cpu.set_reg(13, 0x8000);
    cpu.jump(BASE);
    (cpu, bus)
}

fn thumb_cpu(program: &[u16]) -> (Cpu, Flat) {
    let mut bus = Flat::new();
    for (i, h) in program.iter().enumerate() {
        bus.set_half(BASE + i as u32 * 2, *h);
    }
    let mut cpu = Cpu::new(Arch::V5te, &bus);
    cpu.set_cpsr(mode::SYS);
    cpu.set_reg(13, 0x8000);
    cpu.jump(BASE | 1);
    (cpu, bus)
}

fn interpreter(c: &mut Criterion) {
    let mut group = c.benchmark_group("interpreter");
    group.throughput(Throughput::Elements(1000));

    // A loop of adds, multiplies and a conditional branch, with a store and
    // a load mixed in; executed for 1000 instructions per batch.
    let arm_program = [
        0xE3A0_0000u32, // mov  r0, #0
        0xE3A0_1101,    // mov  r1, #0x1000
        0xE080_0000,    // add  r0, r0, r0
        0xE280_0001,    // add  r0, r0, #1
        0xE000_0091,    // mul  r0, r1, r0
        0xE580_0000,    // str  r0, [r0]
        0xE590_2000,    // ldr  r2, [r0]
        0xE250_0001,    // subs r0, r0, #1
        0x1AFF_FFF8,    // bne  loop
    ];
    group.bench_function("arm_v5te", |b| {
        let (mut cpu, mut bus) = arm_cpu(&arm_program);
        b.iter(|| {
            for _ in 0..1000 {
                cpu.step(&mut bus);
                black_box(&cpu);
            }
        })
    });

    let thumb_program = [
        0x2000u16, // movs r0, #0
        0x2101,    // movs r1, #1
        0x0040,    // lsls r0, r0, #1
        0x1840,    // adds r0, r0, r1
        0x3801,    // subs r0, #1
        0xD1FB,    // bne  loop
    ];
    group.bench_function("thumb_v5te", |b| {
        let (mut cpu, mut bus) = thumb_cpu(&thumb_program);
        b.iter(|| {
            for _ in 0..1000 {
                cpu.step(&mut bus);
                black_box(&cpu);
            }
        })
    });

    group.finish();
}

criterion_group!(benches, interpreter);
criterion_main!(benches);

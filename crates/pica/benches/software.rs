//! Throughput of the software PICA stages: the shader interpreter and the
//! six texture combiners. The baseline the hardware renderer (phase P7) is
//! compared against on the CPU path.

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use pica::regs as reg;
use pica::shader::{Program, Uniforms, Unit};
use pica::tev::{Combiners, Sources};

/// `.xyzw`, nothing negated, every destination component.
const PLAIN: u32 = 0x1B << 23 | 0x1B << 14 | 0x1B << 5 | 0xF;
const END: u32 = 0x22 << 26;

fn op(opcode: u32, dst: u32, src1: u32, src2: u32, descriptor: u32) -> u32 {
    opcode << 26 | dst << 21 | src1 << 12 | src2 << 7 | descriptor
}

fn shader_program() -> Program {
    let code: Vec<u32> = (0..4)
        .map(|row| op(0x02, 0, 0x20 + row, 0, row))
        .chain([
            op(0x00, 0x10, 0, 1, 0),
            op(0x13, 2, 0x10, 0, 0),
            op(0x08, 0x12, 0x10, 2, 1),
            op(0x13, 0, 0x12, 0, 0),
            END,
        ])
        .collect();
    let operands: Vec<u32> = (0..4)
        .map(|row| PLAIN & !0xF | 8 >> row)
        .chain([PLAIN, PLAIN, PLAIN, PLAIN, PLAIN])
        .collect();
    Program { code, operands }
}

fn benches(c: &mut Criterion) {
    let mut group = c.benchmark_group("pica_software");
    group.throughput(Throughput::Elements(1));

    group.bench_function("shader_unit", |b| {
        let program = shader_program();
        let mut uniforms = Uniforms::default();
        uniforms.float[0] = [softfloat::F32(0x4000_0000); 4];
        let mut unit = Unit::default();
        unit.inputs[0] = [softfloat::F32(0x3FC0_0000); 4];
        b.iter(|| {
            let stop = unit.run(&program, &uniforms, 0);
            black_box(stop);
            black_box(unit.outputs);
        })
    });

    group.bench_function("tev_six_stages", |b| {
        let mut regs = vec![0u32; reg::COUNT];
        for stage in 0..6 {
            let id = reg::texenv(stage) as usize;
            regs[id] = 0x03 | 0x03 << 16;
            regs[id + 1] = 0;
            regs[id + 2] = 1 | 1 << 16;
            regs[id + 3] = 0x8040_2010;
            regs[id + 4] = 0;
        }
        let combiners = Combiners::new(&regs);
        let sources = Sources {
            primary: [200, 100, 50, 255],
            fragment_primary: [128, 64, 32, 255],
            fragment_secondary: [1, 2, 3, 4],
            texture: [[10, 20, 30, 40]; 4],
        };
        b.iter(|| {
            black_box(combiners.combine(&sources));
        })
    });

    group.finish();
}

criterion_group!(software_benches, benches);
criterion_main!(software_benches);

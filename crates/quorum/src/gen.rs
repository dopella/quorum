use crate::isa::{Insn, Op, Program, Sys, EXIT, JA};
use crate::rng::Rng;

pub const PROGRAM_ID: [u8; 32] = [0x11; 32];
const PROGRAM: u64 = 0x1_0000_0000;
const STACK: u64 = 0x2_0000_0000;
const HEAP: u64 = 0x3_0000_0000;
const INPUT: u64 = 0x4_0000_0000;
const FRAME: i64 = 4096;
const STACK_BYTES: i64 = 64 * FRAME;
const HEAP_BYTES: i64 = 32 * 1024;

const CONSTANTS: [u64; 24] = [
    0,
    1,
    2,
    7,
    8,
    0x1f,
    0x20,
    0x3f,
    0x40,
    0x7f,
    0x80,
    0xff,
    0x7fff,
    0x8000,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0x1_0000_0000,
    0x8000_0001,
    i64::MAX as u64,
    i64::MIN as u64,
    u64::MAX,
    0xdead_beef_cafe_f00d,
];

const IMMEDIATES: [i32; 14] = [
    0,
    1,
    -1,
    2,
    7,
    31,
    32,
    63,
    64,
    0xff,
    0x7fff,
    -0x8000,
    i32::MAX,
    i32::MIN,
];

const ALU_OPS: [u8; 13] = [
    0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0,
];

const JUMP_OPS: [u8; 11] = [
    0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0xa0, 0xb0, 0xc0, 0xd0,
];

#[derive(Clone, Debug)]
pub struct Case {
    pub program: Program,
    pub rodata: Vec<u8>,
    pub data: Vec<u8>,
    pub budget: u64,
}

impl Case {
    pub fn input(&self) -> Vec<u8> {
        let mut input = Vec::with_capacity(self.data.len() + 48);
        input.extend(0u64.to_le_bytes());
        input.extend((self.data.len() as u64).to_le_bytes());
        input.extend(&self.data);
        input.extend(PROGRAM_ID);
        input
    }
}

struct Gen {
    rng: Rng,
    input_len: usize,
    functions: usize,
    rodata_len: usize,
}

const FUNCTION_TARGET: usize = 1 << 32;

enum Chunk {
    Ops(Vec<Op>),
    Indirect {
        reg: u8,
        target: usize,
    },
    Jump {
        opc: u8,
        dst: u8,
        src: u8,
        imm: i32,
        target: usize,
    },
}

fn plain(opc: u8, dst: u8, src: u8, off: i16, imm: i32) -> Op {
    Op::Plain(Insn::new(opc, dst, src, off, imm))
}

fn mov_imm(dst: u8, imm: i32) -> Op {
    plain(0xb7, dst, 0, 0, imm)
}

fn mov_reg(dst: u8, src: u8) -> Op {
    plain(0xbf, dst, src, 0, 0)
}

impl Gen {
    fn reg(&mut self) -> u8 {
        self.rng.below(10) as u8
    }

    fn src_reg(&mut self) -> u8 {
        if self.rng.chance(8) {
            10
        } else {
            self.reg()
        }
    }

    fn constant(&mut self) -> u64 {
        match self.rng.below(10) {
            0..=5 => self.rng.pick(&CONSTANTS),
            6 => self
                .rng
                .pick(&CONSTANTS)
                .wrapping_add(self.rng.between(-3, 3) as u64),
            7 => 1u64 << self.rng.below(64),
            _ => self.rng.next(),
        }
    }

    fn immediate(&mut self) -> i32 {
        if self.rng.chance(70) {
            self.rng.pick(&IMMEDIATES)
        } else {
            self.rng.next() as u32 as i32
        }
    }

    fn alu(&mut self) -> Vec<Op> {
        let wide = self.rng.chance(60);
        let class = if wide { 0x07 } else { 0x04 };
        let bits = if wide { 64 } else { 32 };
        let op = self.rng.pick(&ALU_OPS);
        let dst = self.reg();
        if op == 0x80 {
            return vec![plain(op | class, dst, 0, 0, 0)];
        }
        let reg_form = self.rng.chance(50);
        let divides = op == 0x30 || op == 0x90;
        let shifts = op == 0x60 || op == 0x70 || op == 0xc0;
        if divides && reg_form {
            let src = loop {
                let candidate = self.reg();
                if candidate != dst {
                    break candidate;
                }
            };
            let mut ops = Vec::new();
            if !self.rng.chance(15) {
                ops.push(plain(0x47, src, 0, 0, 1));
            }
            ops.push(plain(op | class | 0x08, dst, src, 0, 0));
            return ops;
        }
        if reg_form {
            let src = self.src_reg();
            return vec![plain(op | class | 0x08, dst, src, 0, 0)];
        }
        let imm = if divides {
            let value = self.immediate();
            if value == 0 {
                3
            } else {
                value
            }
        } else if shifts {
            self.rng.below(bits) as i32
        } else {
            self.immediate()
        };
        vec![plain(op | class, dst, 0, 0, imm)]
    }

    fn endian(&mut self) -> Vec<Op> {
        let opc = if self.rng.chance(50) { 0xd4 } else { 0xdc };
        let imm = self.rng.pick(&[16, 32, 64]);
        let dst = self.reg();
        vec![plain(opc, dst, 0, 0, imm)]
    }

    fn load_constant(&mut self) -> Vec<Op> {
        let dst = self.reg();
        if self.rng.chance(40) {
            let imm = self.immediate();
            vec![mov_imm(dst, imm)]
        } else {
            vec![Op::Lddw {
                dst,
                value: self.constant(),
            }]
        }
    }

    fn mem_delta(&mut self, limit: i64, size: i64) -> i64 {
        let edge = self.rng.pick(&[0, 1, size, 8, 16]);
        match self.rng.below(10) {
            0..=3 => self.rng.between(0, (limit - size).max(0)),
            4..=5 => limit - size + self.rng.between(-2, 2),
            6 => limit + self.rng.between(-16, 16),
            7 => edge,
            8 => self.rng.between(0, (limit - size).max(0)) & !7,
            _ => self.rng.between(-16, limit + 64),
        }
    }

    fn memory(&mut self) -> Vec<Op> {
        let (width, size) = match self.rng.below(4) {
            0 => (0x10u8, 1i64),
            1 => (0x08, 2),
            2 => (0x00, 4),
            _ => (0x18, 8),
        };
        let adversarial = self.rng.chance(6);
        let region = self.rng.below(10);
        let rodata = !adversarial && region == 8;
        let kind = if rodata { 0 } else { self.rng.below(3) };
        let value_reg = self.reg();
        let imm = self.immediate();
        let access = |value: u8, base: u8, off: i16| -> Op {
            match kind {
                0 => plain(0x61 | width, value, base, off, 0),
                1 => plain(0x62 | width, base, 0, off, imm),
                _ => plain(0x63 | width, base, value, off, 0),
            }
        };
        if self.rng.chance(35) {
            let off = if adversarial {
                let choices = [
                    -FRAME,
                    -FRAME - 1,
                    -size + 1,
                    0,
                    1,
                    size,
                    FRAME - size,
                    FRAME,
                    FRAME + 8,
                ];
                self.rng.pick(&choices)
            } else {
                -self.rng.between(size, FRAME)
            };
            return vec![access(value_reg, 10, off as i16)];
        }
        let (base, limit) = match region {
            0..=2 => (STACK, if adversarial { STACK_BYTES } else { FRAME }),
            3..=4 => (HEAP, HEAP_BYTES),
            5..=7 => (INPUT, self.input_len as i64),
            8 => (PROGRAM, self.rodata_len as i64),
            _ => (self.constant() & !7, 64),
        };
        let delta = if adversarial || region == 9 {
            self.mem_delta(limit, size)
        } else {
            self.rng.between(0, limit - size)
        };
        let pointer = loop {
            let candidate = self.reg();
            if candidate != value_reg || kind == 1 {
                break candidate;
            }
        };
        let off = if adversarial && region != 8 {
            self.rng.between(-4, 4) * size
        } else {
            0
        };
        let load = if region == 8 {
            Op::Rodata {
                dst: pointer,
                delta: delta.max(0) as u64,
            }
        } else {
            Op::Lddw {
                dst: pointer,
                value: base.wrapping_add(delta as u64),
            }
        };
        vec![load, access(value_reg, pointer, off as i16)]
    }

    fn syscall(&mut self) -> Vec<Op> {
        if self.rng.chance(70) {
            vec![Op::Syscall(Sys::Log64)]
        } else {
            vec![Op::Syscall(Sys::LogUnits)]
        }
    }

    fn call(&mut self) -> Vec<Op> {
        let target = self.rng.below(self.functions as u64) as usize;
        vec![Op::Call { target }]
    }

    fn indirect(&mut self, total: usize) -> Chunk {
        let reg = self.reg();
        let target = if self.functions > 0 && self.rng.chance(60) {
            FUNCTION_TARGET + self.rng.below(self.functions as u64) as usize
        } else {
            self.rng.below(total as u64 + 1) as usize
        };
        Chunk::Indirect { reg, target }
    }

    fn jump(&mut self, index: usize, total: usize) -> Chunk {
        let target = if self.rng.chance(4) {
            self.rng.below(index as u64 + 1) as usize
        } else {
            let reach = 1 + self.rng.below(6) as usize;
            (index + 1 + self.rng.below(reach as u64) as usize).min(total)
        };
        if self.rng.chance(6) {
            return Chunk::Jump {
                opc: JA,
                dst: 0,
                src: 0,
                imm: 0,
                target,
            };
        }
        let reg_form = self.rng.chance(50);
        let opc = self.rng.pick(&JUMP_OPS) | 0x05 | if reg_form { 0x08 } else { 0 };
        Chunk::Jump {
            opc,
            dst: self.reg(),
            src: if reg_form { self.src_reg() } else { 0 },
            imm: if reg_form { 0 } else { self.immediate() },
            target,
        }
    }

    fn body(&mut self, count: usize, calls: bool) -> Vec<Op> {
        let mut chunks = Vec::with_capacity(count + 8);
        for reg in 2..=9u8 {
            if self.rng.chance(70) {
                let value = self.constant();
                chunks.push(Chunk::Ops(vec![Op::Lddw { dst: reg, value }]));
            }
        }
        let seeded = chunks.len();
        let total = seeded + count;
        for index in seeded..total {
            let roll = self.rng.below(100);
            let chunk = match roll {
                0..=37 => Chunk::Ops(self.alu()),
                38..=45 => Chunk::Ops(self.load_constant()),
                46..=67 => Chunk::Ops(self.memory()),
                68..=80 => self.jump(index, total),
                81..=84 => Chunk::Ops(self.endian()),
                85..=87 if calls => Chunk::Ops(self.call()),
                88..=89 if calls => self.indirect(total),
                90..=95 => Chunk::Ops(self.syscall()),
                _ => Chunk::Ops(self.alu()),
            };
            chunks.push(chunk);
        }
        let mut starts = Vec::with_capacity(chunks.len() + 1);
        let mut at = 0;
        for chunk in &chunks {
            starts.push(at);
            at += match chunk {
                Chunk::Ops(ops) => ops.len(),
                Chunk::Indirect { .. } => 2,
                Chunk::Jump { .. } => 1,
            };
        }
        starts.push(at);
        let mut flat = Vec::with_capacity(at);
        for chunk in chunks {
            match chunk {
                Chunk::Ops(ops) => flat.extend(ops),
                Chunk::Indirect { reg, target } => {
                    let target = if target >= FUNCTION_TARGET {
                        target
                    } else {
                        starts[target]
                    };
                    flat.push(Op::TextAddr { dst: reg, target });
                    flat.push(plain(0x8d, 0, 0, 0, reg as i32));
                }
                Chunk::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target,
                } => flat.push(Op::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target: starts[target],
                }),
            }
        }
        flat
    }

    fn digest(&self, base: usize, setup: Vec<Op>, words: i32, out: &mut Vec<Op>) {
        out.extend(setup);
        out.push(mov_imm(7, 0));
        out.push(mov_imm(8, words));
        let head = base + out.len();
        out.push(plain(0x79, 9, 6, 0, 0));
        out.push(plain(0xaf, 7, 9, 0, 0));
        out.push(plain(0x27, 7, 0, 0, 16_777_619));
        out.push(plain(0x07, 6, 0, 0, 8));
        out.push(plain(0x17, 8, 0, 0, 1));
        out.push(Op::Jump {
            opc: 0x55,
            dst: 8,
            src: 0,
            imm: 0,
            target: head,
        });
        out.push(mov_reg(1, 7));
        out.push(Op::Syscall(Sys::Log64));
    }

    fn epilogue(&self, base: usize) -> Vec<Op> {
        let mut out = vec![
            plain(0x7b, 10, 0, -8, 0),
            Op::Syscall(Sys::Log64),
            plain(0x79, 1, 10, -8, 0),
            mov_reg(2, 6),
            mov_reg(3, 7),
            mov_reg(4, 8),
            mov_reg(5, 9),
            Op::Syscall(Sys::Log64),
        ];
        let stack = vec![mov_reg(6, 10), plain(0x17, 6, 0, 0, FRAME as i32)];
        self.digest(base, stack, (FRAME / 8) as i32, &mut out);
        let heap = vec![Op::Lddw {
            dst: 6,
            value: HEAP,
        }];
        self.digest(base, heap, 128, &mut out);
        let input = vec![Op::Lddw {
            dst: 6,
            value: INPUT,
        }];
        self.digest(base, input, (self.input_len / 8) as i32, &mut out);
        out.push(mov_imm(0, 0));
        out.push(plain(EXIT, 0, 0, 0, 0));
        out
    }
}

pub fn generate(seed: u64, budget: u64) -> Case {
    let mut rng = Rng::new(seed);
    let data_len = 8 + rng.below(240) as usize;
    let mut data = Vec::with_capacity(data_len);
    for _ in 0..data_len {
        let byte = match rng.below(4) {
            0 => 0,
            1 => 0xff,
            _ => rng.next() as u8,
        };
        data.push(byte);
    }
    let functions = rng.below(4) as usize;
    let main_len = 6 + rng.below(54) as usize;
    let function_lens: Vec<usize> = (0..functions).map(|_| 2 + rng.below(20) as usize).collect();
    let rodata_len = 8 * (1 + rng.below(8) as usize);
    let rodata: Vec<u8> = (0..rodata_len).map(|_| rng.next() as u8).collect();
    let input_len = 16 + data_len + 32;
    let mut builder = Gen {
        rng,
        input_len,
        functions,
        rodata_len,
    };

    let mut main = builder.body(main_len, functions > 0);
    let epilogue = builder.epilogue(main.len());
    main.extend(epilogue);
    let mut regions = vec![main];
    for len in function_lens {
        let mut body = builder.body(len, functions > 0);
        body.push(plain(EXIT, 0, 0, 0, 0));
        regions.push(body);
    }

    let mut bases = Vec::with_capacity(regions.len());
    let mut at = 0;
    for region in &regions {
        bases.push(at);
        at += region.len();
    }
    let mut ops = Vec::with_capacity(at);
    for (index, region) in regions.into_iter().enumerate() {
        for op in region {
            let position = ops.len();
            ops.push(match op {
                Op::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target,
                } => Op::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target: target + bases[index],
                },
                Op::Call { target } if bases[1 + target] == position => plain(JA, 0, 0, 0, 0),
                Op::Call { target } => Op::Call {
                    target: bases[1 + target],
                },
                Op::TextAddr { dst, target } => Op::TextAddr {
                    dst,
                    target: if target >= FUNCTION_TARGET {
                        bases[1 + target - FUNCTION_TARGET]
                    } else {
                        target + bases[index]
                    },
                },
                other => other,
            });
        }
    }
    Case {
        program: Program { ops },
        rodata,
        data,
        budget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_program() {
        let a = generate(42, 1000);
        let b = generate(42, 1000);
        assert_eq!(a.program, b.program);
        assert_eq!(a.data, b.data);
        assert_eq!(a.rodata, b.rodata);
        assert_ne!(a.program, generate(43, 1000).program);
    }

    #[test]
    fn every_target_lands_inside_the_program() {
        for seed in 0..300 {
            let case = generate(seed, 1000);
            let len = case.program.ops.len();
            for op in &case.program.ops {
                match op {
                    Op::Jump { target, .. } | Op::Call { target } | Op::TextAddr { target, .. } => {
                        assert!(*target < len, "seed {seed}: target {target} of {len}")
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn programs_never_write_the_frame_pointer() {
        for seed in 0..300 {
            for op in generate(seed, 1000).program.ops {
                match op {
                    Op::Lddw { dst, .. } | Op::Rodata { dst, .. } | Op::TextAddr { dst, .. } => {
                        assert!(dst < 10)
                    }
                    Op::Plain(insn) if matches!(insn.opc & 7, 4 | 7) => assert!(insn.dst < 10),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn input_matches_the_loader_layout() {
        let case = generate(7, 1000);
        let input = case.input();
        assert_eq!(input.len(), 16 + case.data.len() + 32);
        assert_eq!(&input[8..16], &(case.data.len() as u64).to_le_bytes());
    }
}

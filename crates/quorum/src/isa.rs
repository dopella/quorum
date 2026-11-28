use std::fmt;

pub const EXIT: u8 = 0x95;
pub const LDDW: u8 = 0x18;
pub const JA: u8 = 0x05;
pub const TEXT_OFFSET: u64 = 0xb0;
pub const PROGRAM_BASE: u64 = 0x1_0000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Insn {
    pub opc: u8,
    pub dst: u8,
    pub src: u8,
    pub off: i16,
    pub imm: i32,
}

impl Insn {
    pub const fn new(opc: u8, dst: u8, src: u8, off: i16, imm: i32) -> Self {
        Insn {
            opc,
            dst,
            src,
            off,
            imm,
        }
    }

    pub fn encode(&self) -> [u8; 8] {
        let mut bytes = [0u8; 8];
        bytes[0] = self.opc;
        bytes[1] = (self.src << 4) | (self.dst & 0xf);
        bytes[2..4].copy_from_slice(&self.off.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.imm.to_le_bytes());
        bytes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sys {
    Log64,
    LogUnits,
}

impl Sys {
    pub fn name(self) -> &'static str {
        match self {
            Sys::Log64 => "sol_log_64_",
            Sys::LogUnits => "sol_log_compute_units_",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Plain(Insn),
    Lddw {
        dst: u8,
        value: u64,
    },
    Rodata {
        dst: u8,
        delta: u64,
    },
    Jump {
        opc: u8,
        dst: u8,
        src: u8,
        imm: i32,
        target: usize,
    },
    Call {
        target: usize,
    },
    TextAddr {
        dst: u8,
        target: usize,
    },
    Syscall(Sys),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub ops: Vec<Op>,
}

pub struct Image {
    pub text: Vec<u8>,
    pub syscalls: Vec<(usize, Sys)>,
}

impl Program {
    pub fn slot_starts(&self) -> Vec<usize> {
        let mut starts = Vec::with_capacity(self.ops.len() + 1);
        let mut slot = 0;
        for op in &self.ops {
            starts.push(slot);
            slot += if matches!(
                op,
                Op::Lddw { .. } | Op::Rodata { .. } | Op::TextAddr { .. }
            ) {
                2
            } else {
                1
            };
        }
        starts.push(slot);
        starts
    }

    pub fn assemble(&self) -> Image {
        let starts = self.slot_starts();
        let last = self.ops.len().saturating_sub(1);
        let rodata_base = PROGRAM_BASE + TEXT_OFFSET + starts[self.ops.len()] as u64 * 8;
        let relative = |from: usize, target: usize| -> i64 {
            starts[target.min(last)] as i64 - starts[from] as i64 - 1
        };
        let mut text = Vec::with_capacity(starts[self.ops.len()] * 8);
        let mut syscalls = Vec::new();
        for (index, op) in self.ops.iter().enumerate() {
            match op {
                Op::Plain(insn) => text.extend(insn.encode()),
                Op::Lddw { dst, value } => {
                    text.extend(Insn::new(LDDW, *dst, 0, 0, *value as u32 as i32).encode());
                    text.extend(Insn::new(0, 0, 0, 0, (*value >> 32) as u32 as i32).encode());
                }
                Op::Rodata { dst, delta } => {
                    let value = rodata_base.wrapping_add(*delta);
                    text.extend(Insn::new(LDDW, *dst, 0, 0, value as u32 as i32).encode());
                    text.extend(Insn::new(0, 0, 0, 0, (value >> 32) as u32 as i32).encode());
                }
                Op::TextAddr { dst, target } => {
                    let slot = starts[(*target).min(last)] as u64;
                    let value = PROGRAM_BASE + TEXT_OFFSET + slot * 8;
                    text.extend(Insn::new(LDDW, *dst, 0, 0, value as u32 as i32).encode());
                    text.extend(Insn::new(0, 0, 0, 0, (value >> 32) as u32 as i32).encode());
                }
                Op::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target,
                } => {
                    let off = relative(index, *target) as i16;
                    text.extend(Insn::new(*opc, *dst, *src, off, *imm).encode());
                }
                Op::Call { target } => {
                    let imm = relative(index, *target) as i32;
                    text.extend(Insn::new(0x85, 0, 0, 0, imm).encode());
                }
                Op::Syscall(sys) => {
                    syscalls.push((starts[index], *sys));
                    text.extend(Insn::new(0x85, 0, 0, 0, -1).encode());
                }
            }
        }
        Image { text, syscalls }
    }
}

const ALU_NAMES: [&str; 13] = [
    "add", "sub", "mul", "div", "or", "and", "lsh", "rsh", "neg", "mod", "xor", "mov", "arsh",
];

fn jump_name(opc: u8) -> &'static str {
    match opc & 0xf0 {
        0x00 => "ja",
        0x10 => "jeq",
        0x20 => "jgt",
        0x30 => "jge",
        0x40 => "jset",
        0x50 => "jne",
        0x60 => "jsgt",
        0x70 => "jsge",
        0xa0 => "jlt",
        0xb0 => "jle",
        0xc0 => "jslt",
        _ => "jsle",
    }
}

fn operand(opc: u8, src: u8, imm: i32) -> String {
    if opc & 0x08 != 0 {
        format!("r{src}")
    } else {
        format!("{imm:#x}")
    }
}

fn describe(insn: &Insn) -> String {
    let Insn {
        opc,
        dst,
        src,
        off,
        imm,
    } = *insn;
    let width = |bits: u8| match bits {
        0x00 => 4,
        0x08 => 2,
        0x10 => 1,
        _ => 8,
    };
    match opc & 7 {
        7 | 4 => {
            if opc == 0xd4 || opc == 0xdc {
                let kind = if opc == 0xdc { "be" } else { "le" };
                return format!("{kind}{imm} r{dst}");
            }
            let bits = if opc & 7 == 7 { 64 } else { 32 };
            let name = ALU_NAMES[((opc >> 4) as usize).min(12)];
            if opc & 0xf0 == 0x80 {
                format!("neg{bits} r{dst}")
            } else {
                format!("{name}{bits} r{dst}, {}", operand(opc, src, imm))
            }
        }
        1 => format!("ldx{} r{dst}, [r{src}{off:+}]", width(opc & 0x18) * 8),
        2 => format!("st{} [r{dst}{off:+}], {imm:#x}", width(opc & 0x18) * 8),
        3 => format!("stx{} [r{dst}{off:+}], r{src}", width(opc & 0x18) * 8),
        _ if opc == EXIT => "exit".to_string(),
        _ if opc == 0x8d => format!("callx r{imm}"),
        _ => format!("raw {opc:#04x} dst=r{dst} src=r{src} off={off} imm={imm}"),
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, op) in self.ops.iter().enumerate() {
            let text = match op {
                Op::Plain(insn) => describe(insn),
                Op::Lddw { dst, value } => format!("lddw r{dst}, {value:#x}"),
                Op::Rodata { dst, delta } => format!("lddw r{dst}, rodata+{delta:#x}"),
                Op::Jump {
                    opc,
                    dst,
                    src,
                    imm,
                    target,
                } => {
                    if *opc == JA {
                        format!("ja @{target}")
                    } else {
                        format!(
                            "{}{} r{dst}, {} -> @{target}",
                            jump_name(*opc),
                            "64",
                            operand(*opc, *src, *imm)
                        )
                    }
                }
                Op::Call { target } => format!("call @{target}"),
                Op::TextAddr { dst, target } => format!("lddw r{dst}, text@{target}"),
                Op::Syscall(sys) => format!("syscall {}", sys.name()),
            };
            writeln!(f, "{index:>4}  {text}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit() -> Op {
        Op::Plain(Insn::new(EXIT, 0, 0, 0, 0))
    }

    #[test]
    fn jump_offsets_count_instruction_slots() {
        let program = Program {
            ops: vec![
                Op::Jump {
                    opc: JA,
                    dst: 0,
                    src: 0,
                    imm: 0,
                    target: 2,
                },
                Op::Lddw { dst: 1, value: 7 },
                exit(),
            ],
        };
        let image = program.assemble();
        assert_eq!(image.text.len(), 4 * 8);
        assert_eq!(i16::from_le_bytes([image.text[2], image.text[3]]), 3 - 1);
    }

    #[test]
    fn syscalls_remember_their_slot() {
        let program = Program {
            ops: vec![
                Op::Lddw { dst: 1, value: 0 },
                Op::Syscall(Sys::Log64),
                exit(),
            ],
        };
        let image = program.assemble();
        assert_eq!(image.syscalls, vec![(2, Sys::Log64)]);
        assert_eq!(&image.text[20..24], &(-1i32).to_le_bytes());
    }

    #[test]
    fn rodata_address_follows_the_text_section() {
        let program = Program {
            ops: vec![Op::Rodata { dst: 2, delta: 8 }, exit()],
        };
        let image = program.assemble();
        let lo = u32::from_le_bytes(image.text[4..8].try_into().unwrap()) as u64;
        let hi = u32::from_le_bytes(image.text[12..16].try_into().unwrap()) as u64;
        assert_eq!((hi << 32) | lo, PROGRAM_BASE + TEXT_OFFSET + 3 * 8 + 8);
    }

    #[test]
    fn registers_share_a_byte() {
        let bytes = Insn::new(0xbf, 3, 10, -2, 5).encode();
        assert_eq!(bytes[1], 0xa3);
        assert_eq!(i16::from_le_bytes([bytes[2], bytes[3]]), -2);
    }
}

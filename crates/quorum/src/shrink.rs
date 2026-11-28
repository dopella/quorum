use crate::gen::Case;
use crate::isa::{Insn, Op};

fn without(case: &Case, start: usize, end: usize) -> Option<Case> {
    let removed = end - start;
    let remaining = case.program.ops.len() - removed;
    if remaining == 0 {
        return None;
    }
    let remap = |target: usize| -> usize {
        let moved = if target >= end {
            target - removed
        } else if target >= start {
            start
        } else {
            target
        };
        moved.min(remaining - 1)
    };
    let mut ops = Vec::with_capacity(remaining);
    for (index, op) in case.program.ops.iter().enumerate() {
        if index >= start && index < end {
            continue;
        }
        ops.push(match op {
            Op::Jump {
                opc,
                dst,
                src,
                imm,
                target,
            } => Op::Jump {
                opc: *opc,
                dst: *dst,
                src: *src,
                imm: *imm,
                target: remap(*target),
            },
            Op::Call { target } => Op::Call {
                target: remap(*target),
            },
            Op::TextAddr { dst, target } => Op::TextAddr {
                dst: *dst,
                target: remap(*target),
            },
            other => other.clone(),
        });
    }
    let mut next = case.clone();
    next.program.ops = ops;
    Some(next)
}

fn simplified(op: &Op) -> Vec<Op> {
    match op {
        Op::Lddw { dst, value } => [0u64, 1, *value & 0xffff_ffff, *value >> 32]
            .into_iter()
            .filter(|candidate| candidate != value)
            .map(|candidate| Op::Lddw {
                dst: *dst,
                value: candidate,
            })
            .collect(),
        Op::Rodata { dst, delta } if *delta != 0 => vec![Op::Rodata {
            dst: *dst,
            delta: 0,
        }],
        Op::Plain(insn) => {
            let mut out = Vec::new();
            if insn.imm != 0 && insn.opc & 7 != 5 {
                out.push(Op::Plain(Insn { imm: 0, ..*insn }));
                out.push(Op::Plain(Insn { imm: 1, ..*insn }));
            }
            if insn.off != 0 {
                out.push(Op::Plain(Insn { off: 0, ..*insn }));
            }
            out
        }
        Op::Jump {
            opc,
            dst,
            src,
            imm,
            target,
        } if *imm != 0 => vec![Op::Jump {
            opc: *opc,
            dst: *dst,
            src: *src,
            imm: 0,
            target: *target,
        }],
        _ => Vec::new(),
    }
}

pub fn minimize(
    original: &Case,
    limit: usize,
    mut still_diverges: impl FnMut(&Case) -> bool,
) -> Case {
    let mut best = original.clone();
    let mut evaluations = 0;
    let mut check = |candidate: &Case, evaluations: &mut usize| {
        *evaluations += 1;
        still_diverges(candidate)
    };
    let mut progress = true;
    while progress && evaluations < limit {
        progress = false;
        let mut chunk = (best.program.ops.len() / 2).max(1);
        loop {
            let mut start = 0;
            while start < best.program.ops.len() && evaluations < limit {
                let end = (start + chunk).min(best.program.ops.len());
                match without(&best, start, end) {
                    Some(candidate) if check(&candidate, &mut evaluations) => {
                        best = candidate;
                        progress = true;
                    }
                    _ => start += chunk,
                }
            }
            if chunk == 1 {
                break;
            }
            chunk /= 2;
        }
        for index in 0..best.program.ops.len() {
            if evaluations >= limit {
                break;
            }
            for replacement in simplified(&best.program.ops[index]) {
                let mut candidate = best.clone();
                candidate.program.ops[index] = replacement;
                if check(&candidate, &mut evaluations) {
                    best = candidate;
                    progress = true;
                    break;
                }
            }
        }
    }
    for keep in [8usize, 16, 32] {
        if best.data.len() > keep && evaluations < limit {
            let mut candidate = best.clone();
            candidate.data.truncate(keep);
            if check(&candidate, &mut evaluations) {
                best = candidate;
            }
        }
    }
    if evaluations < limit {
        let mut candidate = best.clone();
        candidate.data.iter_mut().for_each(|byte| *byte = 0);
        if candidate.data != best.data && check(&candidate, &mut evaluations) {
            best = candidate;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::Program;

    fn marker(imm: i32) -> Op {
        Op::Plain(Insn::new(0xb7, 1, 0, 0, imm))
    }

    #[test]
    fn deletion_keeps_the_interesting_instruction() {
        let mut ops: Vec<Op> = (0..20).map(marker).collect();
        ops[13] = marker(4242);
        let case = Case {
            program: Program { ops },
            rodata: vec![0; 8],
            data: vec![9; 40],
            budget: 100,
        };
        let reduced = minimize(&case, 500, |candidate| {
            candidate
                .program
                .ops
                .iter()
                .any(|op| matches!(op, Op::Plain(insn) if insn.imm == 4242))
        });
        assert_eq!(reduced.program.ops, vec![marker(4242)]);
        assert!(reduced.data.len() <= 8);
    }

    #[test]
    fn jump_targets_follow_deletions() {
        let jump = Op::Jump {
            opc: 0x05,
            dst: 0,
            src: 0,
            imm: 0,
            target: 4,
        };
        let case = Case {
            program: Program {
                ops: vec![jump, marker(1), marker(2), marker(3), marker(4), marker(5)],
            },
            rodata: Vec::new(),
            data: Vec::new(),
            budget: 0,
        };
        let shorter = without(&case, 1, 3).unwrap();
        match &shorter.program.ops[0] {
            Op::Jump { target, .. } => assert_eq!(*target, 2),
            other => panic!("unexpected {other:?}"),
        }
    }
}

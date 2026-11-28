use crate::elf;
use crate::engines::{Leansol, Observed, Oracle, Reply};
use crate::gen::Case;
use crate::verdict::{judge, Divergence};

pub enum Verdict {
    Agree(Vec<Observed>),
    Diverge(Vec<Observed>, Divergence),
    Invalid(String),
}

pub struct Harness {
    pub lean: Leansol,
    pub oracle: Oracle,
}

impl Harness {
    pub fn evaluate(&mut self, case: &Case) -> Verdict {
        let elf = elf::write(&case.program.assemble(), &case.rodata);
        let input = case.input();
        let mut observed = match self.oracle.run(&elf, &input, case.budget) {
            Ok(Reply::Ran(observed)) => observed,
            Ok(Reply::Rejected(reason)) => return Verdict::Invalid(reason),
            Err(error) => return Verdict::Invalid(error),
        };
        match self.lean.run(&elf, &case.data, case.budget) {
            Ok(outcome) => observed.insert(
                0,
                Observed {
                    engine: "lean".into(),
                    outcome,
                },
            ),
            Err(reason) => {
                let divergence = Divergence {
                    signature: "lean refused to run".into(),
                    summary: format!("lean: {reason}"),
                };
                return Verdict::Diverge(observed, divergence);
            }
        }
        match judge(&observed) {
            Some(divergence) => Verdict::Diverge(observed, divergence),
            None => Verdict::Agree(observed),
        }
    }
}

use std::{fmt::Write as _, fs, io, path::Path};

use crate::elf;
use crate::engines::{hex, Observed};
use crate::gen::Case;

pub struct Finding {
    pub signature: String,
    pub summary: String,
    pub seed: u64,
    pub index: u64,
    pub original_ops: usize,
    pub case: Case,
    pub observed: Vec<Observed>,
}

pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(48).collect()
}

pub fn outcomes_text(observed: &[Observed]) -> String {
    let mut text = String::new();
    for entry in observed {
        let outcome = &entry.outcome;
        let _ = writeln!(
            text,
            "{:<7} {}  units={}  logs={}",
            entry.engine,
            outcome.status.label(),
            outcome.units,
            outcome.logs.len()
        );
        for log in &outcome.logs {
            let _ = writeln!(text, "          {log}");
        }
    }
    text
}

pub fn save(dir: &Path, number: usize, finding: &Finding) -> io::Result<()> {
    let folder = dir.join(format!("{number:02}-{}", slug(&finding.signature)));
    fs::create_dir_all(&folder)?;
    let image = finding.case.program.assemble();
    fs::write(
        folder.join("program.so"),
        elf::write(&image, &finding.case.rodata),
    )?;
    fs::write(folder.join("program.asm"), finding.case.program.to_string())?;
    fs::write(folder.join("input.hex"), hex(&finding.case.data))?;
    fs::write(
        folder.join("outcomes.txt"),
        outcomes_text(&finding.observed),
    )?;
    let meta = format!(
        "signature  {}\nsummary    {}\nseed       {}\ncase       {}\nreduced    {} ops -> {} ops\nreplay     quorum replay program.so --data {} --budget {}\n",
        finding.signature,
        finding.summary,
        finding.seed,
        finding.index,
        finding.original_ops,
        finding.case.program.ops.len(),
        hex(&finding.case.data),
        finding.case.budget
    );
    fs::write(folder.join("meta.txt"), meta)
}

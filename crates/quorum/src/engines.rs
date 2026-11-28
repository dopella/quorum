use crate::gen::PROGRAM_ID;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Returned,
    DivideByZero,
    AccessViolation,
    CallDepth,
    Budget,
    Overrun,
    Unsupported,
    Other(String),
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Status::Ok => "ok".into(),
            Status::Returned => "returned nonzero".into(),
            Status::DivideByZero => "divide by zero".into(),
            Status::AccessViolation => "access violation".into(),
            Status::CallDepth => "call depth exceeded".into(),
            Status::Budget => "compute budget exceeded".into(),
            Status::Overrun => "execution overrun".into(),
            Status::Unsupported => "unsupported instruction".into(),
            Status::Other(text) => text.clone(),
        }
    }

    pub fn parse(label: &str) -> Status {
        let label = label.trim();
        match label {
            "ok" | "success" => Status::Ok,
            "divide by zero" => Status::DivideByZero,
            "access violation" => Status::AccessViolation,
            "call depth exceeded" => Status::CallDepth,
            "compute budget exceeded" => Status::Budget,
            "execution overrun" | "execution ran past the end of the program" => Status::Overrun,
            "unsupported instruction" => Status::Unsupported,
            other if other.starts_with("returned") || other.starts_with("custom error") => {
                Status::Returned
            }
            other => Status::Other(other.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub status: Status,
    pub units: u64,
    pub logs: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Observed {
    pub engine: String,
    pub outcome: Outcome,
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

pub fn base58(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let zeros = bytes.iter().take_while(|byte| **byte == 0).count();
    let mut digits: Vec<u8> = Vec::new();
    for byte in bytes {
        let mut carry = *byte as u32;
        for digit in digits.iter_mut() {
            carry += (*digit as u32) << 8;
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = String::with_capacity(zeros + digits.len());
    out.extend(std::iter::repeat('1').take(zeros));
    out.extend(
        digits
            .iter()
            .rev()
            .map(|digit| ALPHABET[*digit as usize] as char),
    );
    out
}

pub struct Leansol {
    binary: PathBuf,
    scratch: PathBuf,
}

impl Leansol {
    pub fn new(binary: &Path, scratch_dir: &Path, worker: usize) -> Result<Self, String> {
        if !binary.exists() {
            return Err(format!("leansol binary not found at {}", binary.display()));
        }
        fs::create_dir_all(scratch_dir).map_err(|e| e.to_string())?;
        let scratch = scratch_dir.join(format!("w{worker}-{}.so", std::process::id()));
        Ok(Leansol {
            binary: binary.to_path_buf(),
            scratch,
        })
    }

    pub fn run(&self, elf: &[u8], data: &[u8], budget: u64) -> Result<Outcome, String> {
        fs::write(&self.scratch, elf).map_err(|e| e.to_string())?;
        let output = Command::new(&self.binary)
            .arg("run")
            .arg(&self.scratch)
            .args(["--data", &hex(data), "--program-id", &base58(&PROGRAM_ID)])
            .args(["--budget", &budget.to_string()])
            .output()
            .map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut status = None;
        let mut units = 0;
        let mut logs = Vec::new();
        for line in stdout.lines() {
            if let Some(rest) = line.strip_prefix("result    ") {
                let text = rest.strip_prefix("stopped: ").unwrap_or(rest);
                let name = text.split(" (").next().unwrap_or(text);
                status = Some(Status::parse(name.split(':').next().unwrap_or(name)));
            } else if let Some(rest) = line.strip_prefix("units     ") {
                let digits: String = rest
                    .split(" of ")
                    .next()
                    .unwrap_or("")
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect();
                units = digits.parse().unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("log       ") {
                logs.push(rest.to_string());
            }
        }
        match status {
            Some(status) => Ok(Outcome {
                status,
                units,
                logs,
            }),
            None => Err(String::from_utf8_lossy(&output.stderr)
                .lines()
                .chain(stdout.lines())
                .next()
                .unwrap_or("no output")
                .to_string()),
        }
    }
}

impl Drop for Leansol {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.scratch);
    }
}

pub struct Oracle {
    binary: PathBuf,
    stack_gaps: bool,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub enum Reply {
    Ran(Vec<Observed>),
    Rejected(String),
}

fn spawn(
    binary: &Path,
    stack_gaps: bool,
) -> Result<(Child, ChildStdin, BufReader<ChildStdout>), String> {
    let mut child = Command::new(binary)
        .env("QUORUM_STACK_GAPS", if stack_gaps { "1" } else { "0" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
    let stdin = child.stdin.take().ok_or("oracle stdin unavailable")?;
    let stdout = BufReader::new(child.stdout.take().ok_or("oracle stdout unavailable")?);
    Ok((child, stdin, stdout))
}

impl Oracle {
    pub fn new(binary: &Path, stack_gaps: bool) -> Result<Self, String> {
        let (child, stdin, stdout) = spawn(binary, stack_gaps)?;
        Ok(Oracle {
            binary: binary.to_path_buf(),
            stack_gaps,
            child,
            stdin,
            stdout,
        })
    }

    fn restart(&mut self) -> Result<(), String> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let (child, stdin, stdout) = spawn(&self.binary, self.stack_gaps)?;
        self.child = child;
        self.stdin = stdin;
        self.stdout = stdout;
        Ok(())
    }

    pub fn run(&mut self, elf: &[u8], input: &[u8], budget: u64) -> Result<Reply, String> {
        let input_field = if input.is_empty() {
            "-".to_string()
        } else {
            hex(input)
        };
        let request = format!("{} {} {}\n", hex(elf), input_field, budget);
        match self.exchange(&request) {
            Ok(reply) => Ok(reply),
            Err(_) => {
                self.restart()?;
                Ok(Reply::Ran(vec![Observed {
                    engine: "oracle".into(),
                    outcome: Outcome {
                        status: Status::Other("oracle crashed".into()),
                        units: 0,
                        logs: Vec::new(),
                    },
                }]))
            }
        }
    }

    fn exchange(&mut self, request: &str) -> Result<Reply, String> {
        self.stdin
            .write_all(request.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| e.to_string())?;
        let mut observed = Vec::new();
        let mut current: Option<(String, u64, usize, Status, Vec<String>)> = None;
        loop {
            let mut line = String::new();
            let read = self
                .stdout
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            if read == 0 {
                return Err("oracle closed its output".into());
            }
            let line = line.trim_end_matches(['\n', '\r']);
            if let Some(reason) = line.strip_prefix("REJECT ") {
                return Ok(Reply::Rejected(reason.to_string()));
            }
            if line == "END" {
                break;
            }
            if let Some(rest) = line.strip_prefix("RUN ") {
                if let Some((engine, units, _, status, logs)) = current.take() {
                    observed.push(Observed {
                        engine,
                        outcome: Outcome {
                            status,
                            units,
                            logs,
                        },
                    });
                }
                let mut parts = rest.splitn(4, ' ');
                let engine = parts.next().unwrap_or("").to_string();
                let units = parts.next().and_then(|t| t.parse().ok()).unwrap_or(0);
                let count = parts.next().and_then(|t| t.parse().ok()).unwrap_or(0);
                let status = Status::parse(parts.next().unwrap_or(""));
                current = Some((engine, units, count, status, Vec::new()));
            } else if let Some(log) = line.strip_prefix("LOG ") {
                if let Some(entry) = current.as_mut() {
                    entry.4.push(log.to_string());
                }
            }
        }
        if let Some((engine, units, _, status, logs)) = current.take() {
            observed.push(Observed {
                engine,
                outcome: Outcome {
                    status,
                    units,
                    logs,
                },
            });
        }
        Ok(Reply::Ran(observed))
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_from_both_engines_normalize() {
        assert_eq!(Status::parse("success"), Status::Ok);
        assert_eq!(Status::parse("ok"), Status::Ok);
        assert_eq!(Status::parse("custom error 5"), Status::Returned);
        assert_eq!(Status::parse("returned 0x5"), Status::Returned);
        assert_eq!(
            Status::parse("execution ran past the end of the program"),
            Status::Overrun
        );
    }

    #[test]
    fn base58_keeps_leading_zeros() {
        assert_eq!(base58(&[0u8; 32]), "1".repeat(32));
        assert_eq!(base58(&[0, 0, 1]), "112");
        assert_eq!(base58(b"hello world"), "StV1DL6CwTryKyV");
    }

    #[test]
    fn hex_is_lowercase() {
        assert_eq!(hex(&[0x00, 0xab, 0xff]), "00abff");
    }
}

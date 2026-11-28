mod elf;
mod engines;
mod gen;
mod harness;
mod isa;
mod report;
mod rng;
mod shrink;
mod verdict;
mod wall;

use std::{
    collections::HashMap,
    env, fs,
    io::IsTerminal,
    path::PathBuf,
    process::ExitCode,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use engines::{Leansol, Oracle};
use harness::{Harness, Verdict};
use report::Finding;

macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

const USAGE: &str = "quorum - differential fuzzer for sBPF virtual machines

usage:
  quorum fuzz [options]
  quorum replay PROGRAM.so [--data HEX] [--budget N] [--stack-gaps on|off]

fuzz options:
  --leansol PATH     path to the leansol binary (or set QUORUM_LEANSOL)
  --oracle PATH      path to quorum-oracle (default: next to this binary)
  --cases N          programs to generate (default 20000)
  --seed N           base seed (default 1)
  --budget N         compute-unit budget per program (default 100000)
  --workers N        parallel workers (default: available cores)
  --per-kind N       findings to minimize per divergence kind (default 2)
  --shrink N         evaluation limit per minimization (default 1500)
  --stack-gaps on|off  model sBPF v0 stack frame gaps in the oracle (default off)
  --out DIR          output directory (default quorum-out)
";

struct Options {
    cases: u64,
    seed: u64,
    budget: u64,
    workers: usize,
    per_kind: usize,
    shrink: usize,
    stack_gaps: bool,
    leansol: PathBuf,
    oracle: PathBuf,
    out: PathBuf,
}

#[derive(Default)]
struct Tally {
    agree: u64,
    diverge: u64,
    invalid: u64,
    kinds: HashMap<String, (u64, usize)>,
    outcomes: HashMap<String, u64>,
    invalid_samples: HashMap<String, u64>,
    cells: Vec<[u32; 3]>,
    findings: Vec<Finding>,
}

fn default_oracle() -> PathBuf {
    let mut path = env::current_exe().unwrap_or_default();
    path.set_file_name("quorum-oracle");
    path
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        cases: 20_000,
        seed: 1,
        budget: 100_000,
        workers: thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2),
        per_kind: 2,
        shrink: 1500,
        stack_gaps: false,
        leansol: env::var("QUORUM_LEANSOL")
            .map(PathBuf::from)
            .unwrap_or_default(),
        oracle: default_oracle(),
        out: PathBuf::from("quorum-out"),
    };
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let value = iter.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = |text: &str| -> Result<u64, String> {
            text.parse().map_err(|_| format!("{flag} expects a number"))
        };
        if flag == "--stack-gaps" && value != "on" && value != "off" {
            return Err("--stack-gaps expects on or off".into());
        }
        match flag.as_str() {
            "--leansol" => options.leansol = PathBuf::from(value),
            "--oracle" => options.oracle = PathBuf::from(value),
            "--out" => options.out = PathBuf::from(value),
            "--cases" => options.cases = number(value)?,
            "--seed" => options.seed = number(value)?,
            "--budget" => options.budget = number(value)?,
            "--workers" => options.workers = number(value)?.max(1) as usize,
            "--per-kind" => options.per_kind = number(value)? as usize,
            "--shrink" => options.shrink = number(value)? as usize,
            "--stack-gaps" => options.stack_gaps = value == "on",
            other => return Err(format!("unknown option {other}")),
        }
    }
    if options.leansol.as_os_str().is_empty() {
        return Err("pass --leansol PATH or set QUORUM_LEANSOL".into());
    }
    Ok(options)
}

fn open_harness(options: &Options, worker: usize) -> Result<Harness, String> {
    Ok(Harness {
        lean: Leansol::new(&options.leansol, &options.out.join("scratch"), worker)?,
        oracle: Oracle::new(&options.oracle, options.stack_gaps)?,
    })
}

fn work(
    options: &Options,
    worker: usize,
    tally: &Mutex<Tally>,
    done: &AtomicU64,
) -> Result<(), String> {
    let mut harness = open_harness(options, worker)?;
    let cells = tally.lock().unwrap().cells.len() as u64;
    let mut index = worker as u64;
    while index < options.cases {
        let seed = rng::Rng::stream(options.seed, index).next();
        let case = gen::generate(seed, options.budget);
        let cell = (index * cells / options.cases.max(1)) as usize;
        match harness.evaluate(&case) {
            Verdict::Agree(observed) => {
                let mut tally = tally.lock().unwrap();
                *tally
                    .outcomes
                    .entry(observed[0].outcome.status.label())
                    .or_default() += 1;
                tally.agree += 1;
                tally.cells[cell][0] += 1;
            }
            Verdict::Invalid(reason) => {
                let mut tally = tally.lock().unwrap();
                tally.invalid += 1;
                tally.cells[cell][1] += 1;
                *tally.invalid_samples.entry(reason).or_default() += 1;
            }
            Verdict::Diverge(observed, divergence) => {
                let minimize = {
                    let mut tally = tally.lock().unwrap();
                    tally.diverge += 1;
                    tally.cells[cell][2] += 1;
                    let entry = tally.kinds.entry(divergence.signature.clone()).or_default();
                    entry.0 += 1;
                    if entry.1 < options.per_kind {
                        entry.1 += 1;
                        true
                    } else {
                        false
                    }
                };
                if minimize {
                    let signature = divergence.signature.clone();
                    let reduced = shrink::minimize(&case, options.shrink, |candidate| {
                        matches!(
                            harness.evaluate(candidate),
                            Verdict::Diverge(_, found) if found.signature == signature
                        )
                    });
                    let (observed, summary) = match harness.evaluate(&reduced) {
                        Verdict::Diverge(observed, found) => (observed, found.summary),
                        _ => (observed, divergence.summary.clone()),
                    };
                    let finding = Finding {
                        signature,
                        summary,
                        seed,
                        index,
                        original_ops: case.program.ops.len(),
                        case: reduced,
                        observed,
                    };
                    tally.lock().unwrap().findings.push(finding);
                }
            }
        }
        done.fetch_add(1, Ordering::Relaxed);
        index += options.workers as u64;
    }
    Ok(())
}

fn fuzz(args: &[String]) -> Result<ExitCode, String> {
    let options = parse_options(args)?;
    fs::create_dir_all(&options.out).map_err(|e| e.to_string())?;
    let tally = Mutex::new(Tally {
        cells: vec![[0; 3]; 1000],
        ..Tally::default()
    });
    let done = AtomicU64::new(0);
    let started = Instant::now();
    let failure = Mutex::new(None::<String>);
    thread::scope(|scope| {
        for worker in 0..options.workers {
            let (options, tally, done, failure) = (&options, &tally, &done, &failure);
            scope.spawn(move || {
                if let Err(error) = work(options, worker, tally, done) {
                    *failure.lock().unwrap() = Some(error);
                }
            });
        }
        let total = options.cases;
        let interactive = std::io::stderr().is_terminal();
        let mut ticks = 0u32;
        loop {
            thread::sleep(Duration::from_millis(500));
            let finished = done.load(Ordering::Relaxed);
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let snapshot = tally.lock().unwrap();
            if interactive || ticks % 20 == 0 {
                eprint!(
                    "{}{finished}/{total}  {:.0}/s  agree {}  diverge {}  invalid {}{}",
                    if interactive { "\r" } else { "" },
                    finished as f64 / elapsed,
                    snapshot.agree,
                    snapshot.diverge,
                    snapshot.invalid,
                    if interactive { "   " } else { "\n" }
                );
            }
            ticks += 1;
            drop(snapshot);
            if finished >= total || failure.lock().unwrap().is_some() {
                break;
            }
        }
    });
    eprintln!();
    if let Some(error) = failure.into_inner().unwrap() {
        return Err(error);
    }
    let tally = tally.into_inner().unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let findings_dir = options.out.join("findings");
    let _ = fs::remove_dir_all(&findings_dir);
    let mut findings = tally.findings;
    findings.sort_by(|a, b| a.signature.cmp(&b.signature).then(a.index.cmp(&b.index)));
    for (number, finding) in findings.iter().enumerate() {
        report::save(&findings_dir, number + 1, finding).map_err(|e| e.to_string())?;
    }
    let summary = wall::Summary {
        cases: options.cases,
        agree: tally.agree,
        diverge: tally.diverge,
        invalid: tally.invalid,
        seconds: elapsed,
        seed: options.seed,
        stack_gaps: options.stack_gaps,
        cells: &tally.cells,
        kinds: &tally.kinds,
        outcomes: &tally.outcomes,
        findings: &findings,
    };
    fs::write(options.out.join("wall.html"), wall::render(&summary)).map_err(|e| e.to_string())?;

    say!(
        "{} programs in {:.1}s: {} agree, {} diverge, {} rejected by the verifier",
        options.cases,
        elapsed,
        tally.agree,
        tally.diverge,
        tally.invalid
    );
    let mut kinds: Vec<_> = tally.kinds.iter().collect();
    kinds.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
    for (kind, (count, _)) in kinds {
        say!("  {count:>7}  {kind}");
    }
    if !tally.invalid_samples.is_empty() {
        let mut samples: Vec<_> = tally.invalid_samples.iter().collect();
        samples.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
        say!("verifier rejections:");
        for (reason, count) in samples.into_iter().take(5) {
            say!("  {count:>7}  {reason}");
        }
    }
    say!("report: {}", options.out.join("wall.html").display());
    Ok(if tally.diverge > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn replay(args: &[String]) -> Result<ExitCode, String> {
    let path = args.first().ok_or("replay needs PROGRAM.so")?;
    let mut data = vec![0u8; 8];
    let mut budget = 100_000;
    let mut stack_gaps = false;
    let mut rest = args[1..].iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--data" => {
                data = (0..value.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&value[i..(i + 2).min(value.len())], 16))
                    .collect::<Result<_, _>>()
                    .map_err(|_| "--data expects hex")?
            }
            "--budget" => budget = value.parse().map_err(|_| "--budget expects a number")?,
            "--stack-gaps" => stack_gaps = value == "on",
            other => return Err(format!("unknown option {other}")),
        }
    }
    let leansol = PathBuf::from(env::var("QUORUM_LEANSOL").map_err(|_| "set QUORUM_LEANSOL")?);
    let elf = fs::read(path).map_err(|e| e.to_string())?;
    let mut input = Vec::new();
    input.extend(0u64.to_le_bytes());
    input.extend((data.len() as u64).to_le_bytes());
    input.extend(&data);
    input.extend(gen::PROGRAM_ID);
    let scratch = env::temp_dir().join("quorum-replay");
    let lean = Leansol::new(&leansol, &scratch, 0)?;
    let mut oracle = Oracle::new(&default_oracle(), stack_gaps)?;
    let mut observed = Vec::new();
    match oracle.run(&elf, &input, budget)? {
        engines::Reply::Ran(entries) => observed = entries,
        engines::Reply::Rejected(reason) => say!("oracle rejected the program: {reason}"),
    }
    observed.insert(
        0,
        engines::Observed {
            engine: "lean".into(),
            outcome: lean.run(&elf, &data, budget)?,
        },
    );
    say!("{}", report::outcomes_text(&observed).trim_end());
    match verdict::judge(&observed) {
        Some(divergence) => {
            say!("\ndiverges: {}", divergence.summary);
            Ok(ExitCode::from(1))
        }
        None => {
            say!("\nall engines agree");
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("fuzz") => fuzz(&args[1..]),
        Some("replay") => replay(&args[1..]),
        _ => {
            say!("{}", USAGE.trim_end());
            return ExitCode::SUCCESS;
        }
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("quorum: {error}");
            ExitCode::from(2)
        }
    }
}

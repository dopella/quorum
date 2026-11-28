use std::{
    io::{self, BufRead, Write},
    ptr::NonNull,
    sync::Arc,
};

use solana_sbpf::{
    aligned_memory::AlignedMemory,
    declare_builtin_function, ebpf,
    elf::Executable,
    error::EbpfError,
    memory_region::{MemoryMapping, MemoryRegion},
    program::{BuiltinProgram, SBPFVersion},
    test_utils::create_memory_mapping,
    verifier::RequisiteVerifier,
    vm::{CallFrame, Config, ContextObject, EbpfVm, ExecutionMode},
};

const HEAP_BYTES: usize = 32 * 1024;
const SYSCALL_COST: u64 = 100;

struct Ctx {
    remaining: u64,
    memory_mapping: MemoryMapping,
    logs: Vec<String>,
}

impl Ctx {
    fn new(remaining: u64) -> Self {
        let memory_mapping =
            unsafe { MemoryMapping::new(vec![], &Config::default(), SBPFVersion::Reserved) }
                .unwrap();
        Ctx {
            remaining,
            memory_mapping,
            logs: Vec::new(),
        }
    }

    fn charge(&mut self, cost: u64) -> Result<(), Box<dyn std::error::Error>> {
        if self.remaining < cost {
            self.remaining = 0;
            return Err("compute budget exhausted in syscall".into());
        }
        self.remaining -= cost;
        Ok(())
    }
}

impl ContextObject for Ctx {
    fn consume(&mut self, amount: u64) {
        self.remaining = self.remaining.saturating_sub(amount);
    }

    fn get_remaining(&self) -> u64 {
        self.remaining
    }

    fn active_mapping_ptr(&mut self) -> NonNull<MemoryMapping> {
        NonNull::from_ref(&self.memory_mapping)
    }
}

declare_builtin_function!(
    SyscallLog64,
    fn rust(
        ctx: &mut Ctx,
        a: u64,
        b: u64,
        c: u64,
        d: u64,
        e: u64,
    ) -> Result<u64, Box<dyn std::error::Error>> {
        ctx.charge(SYSCALL_COST)?;
        ctx.logs
            .push(format!("{a:#x}, {b:#x}, {c:#x}, {d:#x}, {e:#x}"));
        Ok(0)
    }
);

declare_builtin_function!(
    SyscallLogUnits,
    fn rust(
        ctx: &mut Ctx,
        _a: u64,
        _b: u64,
        _c: u64,
        _d: u64,
        _e: u64,
    ) -> Result<u64, Box<dyn std::error::Error>> {
        ctx.charge(SYSCALL_COST)?;
        let left = ctx.remaining;
        ctx.logs
            .push(format!("consumption: {left} units remaining"));
        Ok(0)
    }
);

struct Report {
    engine: &'static str,
    status: String,
    units: u64,
    logs: Vec<String>,
}

fn config() -> Config {
    let gaps = std::env::var("QUORUM_STACK_GAPS").map_or(true, |value| value != "0");
    Config {
        enable_stack_frame_gaps: gaps,
        ..Config::default()
    }
}

fn loader() -> Arc<BuiltinProgram<Ctx>> {
    let mut loader = BuiltinProgram::new_loader(config());
    loader
        .register_definition::<SyscallLog64>("sol_log_64_")
        .unwrap();
    loader
        .register_definition::<SyscallLogUnits>("sol_log_compute_units_")
        .unwrap();
    Arc::new(loader)
}

fn classify(error: &EbpfError) -> String {
    match error {
        EbpfError::DivideByZero => "divide by zero",
        EbpfError::AccessViolation(..) | EbpfError::StackAccessViolation(..) => "access violation",
        EbpfError::CallDepthExceeded => "call depth exceeded",
        EbpfError::ExceededMaxInstructions => "compute budget exceeded",
        EbpfError::ExecutionOverrun => "execution overrun",
        EbpfError::UnsupportedInstruction | EbpfError::InvalidInstruction => {
            "unsupported instruction"
        }
        EbpfError::SyscallError(inner) if inner.to_string().contains("budget") => {
            "compute budget exceeded"
        }
        other => return format!("other: {other:?}").replace(['\n', '\r'], " "),
    }
    .to_string()
}

fn run(
    executable: &Executable<Ctx>,
    input: &[u8],
    budget: u64,
    mode: ExecutionMode,
    engine: &'static str,
) -> Report {
    let mut mode = mode;
    let mut ctx = Ctx::new(budget);
    let mut stack = AlignedMemory::zero_filled(executable.get_config().stack_size());
    let mut heap = AlignedMemory::zero_filled(HEAP_BYTES);
    let mut buffer = input.to_vec();
    let stack_len = stack.len();
    ctx.memory_mapping = create_memory_mapping(
        executable,
        &mut stack,
        &mut heap,
        vec![MemoryRegion::new(&raw mut buffer[..], ebpf::MM_INPUT_START)],
        None,
    )
    .unwrap();
    let mut call_frames = vec![CallFrame::default(); executable.get_config().max_call_depth];
    let mut vm = EbpfVm::new(
        executable.get_loader().clone(),
        executable.get_sbpf_version(),
        &mut ctx,
        stack_len,
    );
    vm.registers[1] = ebpf::MM_INPUT_START;
    vm.registers[2] = ebpf::MM_INPUT_START + 16;
    let (units, result) = vm.execute_program(executable, &mut mode, &mut call_frames);
    let status = match Result::<u64, EbpfError>::from(result) {
        Ok(0) => "ok".to_string(),
        Ok(code) => format!("returned {code:#x}"),
        Err(error) => classify(&error),
    };
    drop(vm);
    Report {
        engine,
        status,
        units,
        logs: ctx.logs,
    }
}

fn decode(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

fn execute(elf: &[u8], input: &[u8], budget: u64) -> Result<Vec<Report>, String> {
    let executable = Executable::<Ctx>::from_elf(elf, loader()).map_err(|e| e.to_string())?;
    executable
        .verify::<RequisiteVerifier>()
        .map_err(|e| e.to_string())?;
    let mut reports = vec![run(
        &executable,
        input,
        budget,
        ExecutionMode::Interpreted,
        "interp",
    )];
    if executable.jit_compile().is_ok() {
        reports.push(run(&executable, input, budget, ExecutionMode::Jit, "jit"));
    }
    Ok(reports)
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_whitespace();
        let parsed = (|| {
            let elf = decode(fields.next()?)?;
            let input = match fields.next()? {
                "-" => Vec::new(),
                hex => decode(hex)?,
            };
            let budget = fields.next()?.parse::<u64>().ok()?;
            Some((elf, input, budget))
        })();
        let Some((elf, input, budget)) = parsed else {
            writeln!(out, "REJECT malformed request").unwrap();
            out.flush().unwrap();
            continue;
        };
        match execute(&elf, &input, budget) {
            Err(reason) => {
                writeln!(out, "REJECT {}", reason.replace('\n', " ")).unwrap();
            }
            Ok(reports) => {
                for report in reports {
                    writeln!(
                        out,
                        "RUN {} {} {} {}",
                        report.engine,
                        report.units,
                        report.logs.len(),
                        report.status
                    )
                    .unwrap();
                    for log in &report.logs {
                        writeln!(out, "LOG {log}").unwrap();
                    }
                }
                writeln!(out, "END").unwrap();
            }
        }
        out.flush().unwrap();
    }
}

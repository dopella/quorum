# quorum

![ci](https://github.com/dopella/quorum/actions/workflows/ci.yml/badge.svg)

differential fuzzer for sBPF virtual machines. it generates random valid programs, runs each one on three engines, and flags every program where they disagree.

| engine | what it is |
| --- | --- |
| `lean` | [leansol](https://github.com/MidTermDev/lean-Solana-client), the Lean 4 sBPF vm |
| `interp` | the interpreter from Anza's `solana-sbpf` 0.28.0 |
| `jit` | the x86 jit from the same crate |

each program is one ELF, built by one writer, verified by Anza's verifier, then handed to all three engines. programs log their registers and a digest of stack, heap and input memory, so state differences show up even when execution succeeds. a disagreement on status, logs, or (for finished runs) compute units is a finding. findings are delta-minimized automatically.

## results so far

against leansol v0.16.0 (commit `2c2c7e8`, 28 Nov 2026), which translates programs to x86-64 at load time on CPUs that support it. 100,000 programs, seed 1, stack gaps off.

| leansol | agree | diverge |
| --- | --- | --- |
| upstream | 98,395 | 1,605 |
| with [`patches/0001-meter-before-log.patch`](patches/0001-meter-before-log.patch) | 100,000 | 0 |

every divergence on upstream is the same one: a log line emitted past the compute budget. the same difference reproduced on every leansol commit i tried, from `8fd4606` to v0.16.0. with the patch applied, interpreter, jit and leansol agree on all 100,000 programs (and on 670,000 in earlier runs against v0.14.0), and leansol's own test suite passes (32 of 32 on v0.16.0). see [FINDINGS.md](FINDINGS.md) for the root causes and replayable repros in [`repros/`](repros).

## run it

```
git clone https://github.com/MidTermDev/lean-Solana-client
make -C lean-Solana-client

cargo build --release
export QUORUM_LEANSOL=$PWD/lean-Solana-client/build/leansol
./target/release/quorum fuzz --cases 100000
```

output lands in `quorum-out/`: `wall.html` (open it in a browser), and `findings/` with one folder per minimized divergence (`program.so`, `program.asm`, `outcomes.txt`, `meta.txt`).

replay any finding:

```
quorum replay program.so --data HEX --budget 100000
```

options: `--cases`, `--seed`, `--budget`, `--workers`, `--per-kind`, `--shrink`, `--stack-gaps on|off`, `--oracle`, `--out`. runs are deterministic for a given seed and case count.

needs a recent stable Rust. built and tested on 1.97; `solana-sbpf` 0.28.0 does not build on 1.91. about 600 programs per second on 8 workers, dominated by process spawn for leansol.

## layout

```
crates/quorum    generator, ELF writer, harness, minimizer, report
crates/oracle    runs a program on the interpreter and the jit, prints outcomes
prover-fuzz/     differential fuzzer for the leanc prover, in python
repros/          minimized programs for each finding
patches/         fix for leansol (MIT, same license as leansol)
docs/            sample report
```

`quorum` has no dependencies. only the oracle depends on `solana-sbpf`.

## prover-fuzz

a second tool in the same spirit: it fuzzes the prover in `leanc`, which removes runtime checks it can prove never fire, by compiling each generated program with and without `--keep-checks` and comparing the two. 1,249,726 programs, no differences, and a planted-bug control that the fuzzer catches. see [prover-fuzz/README.md](prover-fuzz/README.md).

## license

MIT. the leansol patch in `patches/` contains leansol's source lines and stays under leansol's own MIT license, a copy of which sits next to it.

## limits

- the syscall surface is `sol_log_64_` and `sol_log_compute_units_`. their ordering matches `agave-syscalls`, whose logging syscalls charge the meter before they write the log line (checked in the v3.1.8 and 4.0.0-rc.0 sources). the unit costs are modeled values, and the oracle links `solana-sbpf`, not that crate. widening this to the real syscalls is the obvious next step.
- leansol only translates programs to machine code on CPUs that have the instructions it needs. on any other machine the run covers its interpreter only.
- the oracle mirrors leansol's entry convention: `r1` is the input pointer and `r2` the instruction data pointer. leansol is moving fast, so rerun the fuzzer after pulling.
- programs that read their own code bytes are not generated. the loader rewrites call immediates in memory, so leansol and Anza see different bytes there. it is a real difference but not a useful one.
- `--stack-gaps` defaults to off. see FINDINGS.md.

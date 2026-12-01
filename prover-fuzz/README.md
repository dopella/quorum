# prover-fuzz

differential fuzzer for the prover pass in `leanc`, the Lean to x86 compiler inside [lean-Solana-client](https://github.com/MidTermDev/lean-Solana-client).

`leanc` removes runtime checks (array bounds, `Nat` overflow, match fall-through) when its prover shows they can never fire. a wrong proof would mean a program silently reads out of bounds or wraps around. `leanc --keep-checks` compiles the same program with those checks kept, so it is its own oracle: run both builds, and any difference in output or exit code means the prover removed a check that fires.

## how it works

1. generate a small Lean program from one of ten families (array indexing, `Nat` arithmetic near 2⁶⁴, loops with growing and shrinking arrays, masks and shifts, modulo by an array size that may be zero, truncated subtraction, `UInt64.toNat` arithmetic, geometric growth in loops, variable shifts).
2. every family comes in two variants, chosen by construction. in the `sound` variant the guard is exactly tight, so the check can never fire. in the `edge` variant the guard is one step too loose, so the check fires on a boundary input. a correct prover removes the first and keeps the second.
3. compile with and without `--keep-checks`, run both, compare stdout and exit code.

## run it

```
git clone https://github.com/MidTermDev/lean-Solana-client
make -C lean-Solana-client

python3 prover-fuzz/fuzz.py --repo lean-Solana-client --count 20000
```

needs python 3.8 or newer and nothing else. options: `--seed`, `--count`, `--workers`, `--leanc`, `--out`. runs are deterministic for a given seed and count. the exit code is 1 when any program differs, and each differing program is written to `--out` as a `.lean` file with a `.txt` report.

## results

against lean-Solana-client between 29 Nov and 1 Dec 2026 (latest commit tested: `8599af8`):

| | programs |
| --- | --- |
| compared | 1,249,726 |
| builds differ | 0 |
| discarded (did not compile in either mode) | 274 |

the prover removed 84% of the checks in `sound` programs and 76% in `edge` programs (the rest of those are loop bounds and other checks that are safe in both variants), so it is being exercised, not just skipped.

## control

a clean result only means something if the fuzzer can see a bug. `mutation-check.sh` copies the compiler, plants a bug in its prover (every `Nat` overflow check is declared safe), rebuilds it from the C source, and runs the fuzzer. on the planted bug the fuzzer reported 287 differing builds out of 2,000 programs.

```
prover-fuzz/mutation-check.sh lean-Solana-client 2000
```

## limits

- it covers the check kinds above. match fall-through, `Option.get!` and `panic!` are not generated yet.
- from reading `leanc/prove.c`, the prover only removes a `Nat` overflow check when it shows the value stays below 2⁶², while the real overflow point is 2⁶⁴. off-by-one bugs at the numeric edge cannot hurt it, so the generator spends its effort on the reasoning: loops, truncated subtraction, modulo and bounds that depend on array size.
- a clean run says no counterexample was found in this generated space, not that the prover is proven correct.

# findings

both reproduce with the programs in `repros/`. replay with `quorum replay program.so --data HEX --budget 100000`; the exact command is in each `meta.txt`.

## 1. an unaffordable syscall still logs

`repros/budget-boundary-log`

```
0  lddw r7, 0x1
1  syscall sol_log_64_
2  jslt64 r0, r7 -> @0
```

the loop logs until the budget runs out. leansol adds the 100 unit cost, emits the log line, and only then checks the budget, so it produces one more log line than the interpreter and the jit, which charge first and fail before logging.

cause: in `lib/Solana/Sbpf.lean` the four logging syscalls push their line before the `units > budget` check, which comes after the syscall branch. the fix remembers the log count before the syscall and drops the new line if the meter ran out. see `patches/0001-meter-before-log.patch`. it applies cleanly to v0.14.0 and v0.16.0. with it applied, 100,000 of 100,000 programs agree on v0.16.0, and 670,000 of 670,000 on v0.14.0.

checked against Agave: in `agave-syscalls`, each logging syscall calls `consume_compute_meter(...)?` before it writes anything, so a call the budget cannot pay for fails without logging (`SyscallLogU64`, `SyscallLogBpfComputeUnits`, `SyscallLogPubkey` and `SyscallLog`, in the v3.1.8 and 4.0.0-rc.0 sources). the oracle's unit costs are still modeled values, so unit counts are comparable between the engines but are not claimed to be Agave's exact numbers.

## 2. stack frame gaps (configuration, not a bug)

`repros/stack-frame-gaps`, run with `--stack-gaps on`

```
0  lddw r6, 0x20003ffff
1  stx8 [r6+3], r9
2  syscall sol_log_64_
3  exit
```

in sBPF v0, `solana-sbpf` leaves a 4 KiB gap after every 4 KiB stack frame (SIMD-0166 removes this in later versions). the store lands in a valid frame of the gapped layout, but past the end of leansol's flat 256 KiB stack array, so leansol faults. it goes the other way too: a store at `r10+0`, the end of frame 0, faults on the interpreter and succeeds on leansol. callee `r10` values and call depth outcomes diverge as well.

whether this matters depends on the validator's runtime configuration, which gates gaps behind a feature. that is why the oracle defaults to gaps off, and why this is reported as a configuration difference rather than a bug.

## not a finding: a call to itself

one program in 330,000 made a `call` whose target is the call itself. its relative offset is -1, which is also the marker for an unresolved syscall, so leansol reads a recursive call while the Anza loader reads a syscall that does not exist. no compiler emits this and the encoding is ambiguous, so the generator no longer produces it.

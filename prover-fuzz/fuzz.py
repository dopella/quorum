#!/usr/bin/env python3
import argparse
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from multiprocessing import Pool

WORD = 1 << 64


def evaluate(expr, x, y):
    kind = expr[0]
    if kind == "x":
        return x
    if kind == "y":
        return y
    if kind == "c":
        return expr[1]
    left = evaluate(expr[1], x, y)
    if left is None:
        return None
    if kind == "<<":
        value = left << expr[2]
    elif kind == ">>":
        value = left >> expr[2]
    elif kind == "/":
        value = left // expr[2]
    else:
        right = evaluate(expr[2], x, y)
        if right is None:
            return None
        value = left + right if kind == "+" else left * right
    return value if value < WORD else None


def render(expr):
    kind = expr[0]
    if kind in ("x", "y"):
        return kind
    if kind == "c":
        return str(expr[1])
    if kind in ("<<", ">>"):
        return "(%s %s %d)" % (render(expr[1]), "<<<" if kind == "<<" else ">>>", expr[2])
    if kind == "/":
        return "(%s / %d)" % (render(expr[1]), expr[2])
    return "(%s %s %s)" % (render(expr[1]), kind, render(expr[2]))


def random_expr(rng, depth):
    if depth == 0 or rng.random() < 0.25:
        return rng.choice([("x",), ("y",), ("c", rng.choice([1, 2, 3, 5, 7, 255, 65535]))])
    op = rng.choice(["+", "+", "*", "*", "<<", ">>", "/"])
    if op in ("<<", ">>"):
        return (op, random_expr(rng, depth - 1), rng.randint(1, 12))
    if op == "/":
        return (op, random_expr(rng, depth - 1), rng.choice([2, 3, 7, 10]))
    return (op, random_expr(rng, depth - 1), random_expr(rng, depth - 1))


def largest_safe_x(expr, y):
    if evaluate(expr, 0, y) is None:
        return None
    low, high = 0, WORD - 1
    while low < high:
        mid = (low + high + 1) // 2
        if evaluate(expr, mid, y) is None:
            high = mid - 1
        else:
            low = mid
    return low


def boundary_values(rng, top):
    values = {0, 1, 2, top, top + 1}
    if top > 2:
        values.add(top - 1)
    if top > 100:
        values.add(rng.randrange(top))
    return sorted(v for v in values if 0 <= v < WORD)


def literals(values):
    return ", ".join(str(v) for v in values)


def main_two(xs, ys, second="y"):
    return (
        "def main : IO Unit := do\n"
        "  let xs : Array Nat := #[%s]\n"
        "  let ys : Array Nat := #[%s]\n"
        "  for x in xs do\n"
        "    for %s in ys do\n"
        "      IO.println (f x %s)\n"
    ) % (literals(xs), literals(ys), second, second)


def main_one(values, name="m", kind="Nat"):
    return (
        "def main : IO Unit := do\n"
        "  let vs : Array %s := #[%s]\n"
        "  for %s in vs do\n"
        "    IO.println (f %s)\n"
    ) % (kind, literals(values), name, name)


def label(family, sound):
    return "%s-%s" % (family, "sound" if sound else "edge")


def family_nat(rng):
    expr = random_expr(rng, rng.randint(1, 3))
    y_top = rng.choice([0, 1, 3, 255, 65535, 4294967295, 1 << rng.randint(1, 40), rng.randrange(1, 1 << 40)])
    x_top = largest_safe_x(expr, y_top)
    if x_top is None or x_top == WORD - 1:
        return None
    sound = rng.random() < 0.5
    x_guard = x_top if sound else x_top + 1
    body = render(expr)
    form = rng.choice(["and", "lt", "nested", "early"])
    if form == "and":
        text = "def f (x : Nat) (y : Nat) : Nat :=\n  if x ≤ %d ∧ y ≤ %d then %s else 0\n" % (x_guard, y_top, body)
    elif form == "lt":
        text = "def f (x : Nat) (y : Nat) : Nat :=\n  if x < %d ∧ y < %d then %s else 0\n" % (x_guard + 1, y_top + 1, body)
    elif form == "nested":
        text = "def f (x : Nat) (y : Nat) : Nat :=\n  if x ≤ %d then\n    if y ≤ %d then %s else 0\n  else 0\n" % (x_guard, y_top, body)
    else:
        text = "def f (x : Nat) (y : Nat) : Nat := Id.run do\n  if x > %d then return 0\n  if y > %d then return 0\n  return %s\n" % (x_guard, y_top, body)
    program = text + "\n" + main_two(boundary_values(rng, x_guard), boundary_values(rng, y_top))
    return label("nat-" + form, sound), program


def family_index(rng):
    size = rng.randint(1, 40)
    c1, c2, c3 = rng.randint(1, 4), rng.randint(0, 3), rng.randint(0, 5)
    y_top = rng.randint(0, 6)
    room = size - 1 - c2 * y_top - c3
    if room < 0:
        return None
    sound = rng.random() < 0.5
    x_guard = room // c1 if sound else (size - c2 * y_top - c3 + c1 - 1) // c1
    index = "%d * x + %d * y + %d" % (c1, c2, c3)
    array = "Array.replicate %d 9" % size
    form = rng.choice(["direct", "size", "set", "rev"])
    x_inputs, y_inputs = x_guard, y_top
    if form == "direct":
        text = ("def f (x : Nat) (y : Nat) : Nat := Id.run do\n  let a : Array Nat := %s\n"
                "  if x ≤ %d ∧ y ≤ %d then return a[%s]!\n  return 0\n") % (array, x_guard, y_top, index)
    elif form == "size":
        bound = "<" if sound else "≤"
        text = ("def f (x : Nat) (y : Nat) : Nat := Id.run do\n  let a : Array Nat := %s\n"
                "  if x ≤ 1000 ∧ y ≤ 1000 then\n    if (%s) %s a.size then return a[%s]!\n  return 0\n") % (array, index, bound, index)
        x_inputs, y_inputs = 40, 6
    elif form == "set":
        text = ("def f (x : Nat) (y : Nat) : Nat := Id.run do\n  let mut a : Array Nat := %s\n"
                "  if x ≤ %d ∧ y ≤ %d then\n    a := a.set! (%s) 5\n  return a[0]! + a.size\n") % (array, x_guard, y_top, index)
    else:
        lower = "0 < x ∧ " if sound else ""
        text = ("def f (x : Nat) (y : Nat) : Nat := Id.run do\n  let a : Array Nat := %s\n"
                "  if %sx ≤ %d then return a[%d - x]!\n  return 0\n") % (array, lower, size, size)
        x_inputs, y_inputs = size, 0
    xs = sorted({v for v in (0, 1, 2, x_inputs - 1, x_inputs, x_inputs + 1, x_inputs + 2) if v >= 0})
    ys = list(range(0, y_inputs + 2))
    return label("index-" + form, sound), text + "\n" + main_two(xs, ys)


def family_loop(rng):
    size = rng.randint(2, 30)
    kind = rng.choice(["for", "while", "grow", "pop", "break"])
    sound = rng.random() < 0.5
    offset = rng.randint(0, 3)
    start = rng.randint(0, 3)
    step = rng.randint(1, 4)
    head = "def f (m : Nat) : Nat := Id.run do\n"
    if kind == "for":
        limit = size - offset if sound else size - offset + 1
        if limit < 0:
            return None
        text = head + ("  let a : Array Nat := Array.replicate %d 3\n  let mut s := 0\n  if m ≤ %d then\n"
                       "    for i in [%d:m] do\n      s := s + a[i + %d]!\n  return s\n") % (size, limit, start, offset)
    elif kind == "while":
        limit = size if sound else size + 1
        text = head + ("  let a : Array Nat := Array.replicate %d 3\n  let mut s := 0\n  let mut i := %d\n  if m ≤ %d then\n"
                       "    while i < m do\n      s := s + a[i]!\n      i := i + %d\n  return s\n") % (size, start, limit, step)
    elif kind == "grow":
        extra = 0 if sound else 1
        text = head + ("  let mut a : Array Nat := #[]\n  for i in [0:m] do\n    a := a.push i\n  let mut s := 0\n  if m ≤ %d then\n"
                       "    for i in [0:m + %d] do\n      s := s + a[i]!\n  return s\n") % (size, extra)
    elif kind == "pop":
        top = size - 2 if sound else size - 1
        text = head + ("  let mut a : Array Nat := Array.replicate %d 4\n  let mut s := 0\n  if m + 1 ≤ %d then\n"
                       "    for i in [0:m] do\n      a := a.pop\n      s := s + a[%d - i]!\n  return s\n") % (size, size, top)
    else:
        last = size - 1 if sound else size
        text = head + ("  let a : Array Nat := Array.replicate %d 3\n  let mut s := 0\n  if m ≤ %d then\n    for i in [0:m] do\n"
                       "      if i %% 3 == 0 then continue\n      if i > %d then break\n      s := s + a[i]!\n  return s\n") % (size, size + 5, last)
    return label("loop-" + kind, sound), text + "\n" + main_one(list(range(0, size + 6)))


def family_mask(rng):
    kind = rng.choice(["and", "shr", "umod"])
    sound = rng.random() < 0.5
    if kind == "and":
        mask = (1 << rng.randint(1, 12)) - 1
        size = mask + 1 if sound else mask
        index = "(u &&& %d).toNat" % mask
        values = [0, 1, mask - 1, mask, mask + 1, WORD - 1, 12345]
    elif kind == "shr":
        shift = rng.randint(50, 63)
        top = (WORD - 1) >> shift
        size = top + 1 if sound else top
        index = "(u >>> %d).toNat" % shift
        values = [0, 1, WORD - 1, WORD >> 1, top << shift, (top << shift) - 1]
    else:
        modulus = rng.randint(2, 300)
        size = modulus if sound else modulus - 1
        index = "(u %% %d).toNat" % modulus
        values = [0, 1, modulus - 1, modulus, modulus + 1, WORD - 1]
    values = sorted({v % WORD for v in values})
    text = "def f (u : UInt64) : Nat := Id.run do\n  let a : Array Nat := Array.replicate %d 5\n  return a[%s]!\n" % (size, index)
    return label("mask-" + kind, sound), text + "\n" + main_one(values, "u", "UInt64")


def family_modulo(rng):
    kind = rng.choice(["size", "var", "div"])
    sound = rng.random() < 0.5
    head = "def f (m : Nat) (x : Nat) : Nat := Id.run do\n"
    if kind == "size":
        guard = "0 < m" if sound else "m < 100"
        text = head + "  let a : Array Nat := Array.replicate m 5\n  if %s then return a[x %% a.size]!\n  return 0\n" % guard
    elif kind == "var":
        guard = "0 < m ∧ m ≤ 16" if sound else "m ≤ 17"
        text = head + "  let a : Array Nat := Array.replicate 16 5\n  if %s then return a[x %% m]!\n  return 0\n" % guard
    elif sound:
        text = head + "  let a : Array Nat := Array.replicate 16 5\n  if 0 < m then return a[(x / m) %% 16]!\n  return 0\n"
    else:
        text = head + "  let a : Array Nat := Array.replicate 16 5\n  return a[x / m]!\n"
    text = text.replace("%%", "%")
    ms = [0, 1, 2, 3, 15, 16, 17, 99, 100]
    xs = [0, 1, 5, 15, 16, 17, 100, 1 << 40]
    program = (
        "def main : IO Unit := do\n  let ms : Array Nat := #[%s]\n  let xs : Array Nat := #[%s]\n"
        "  for m in ms do\n    for x in xs do\n      IO.println (f m x)\n"
    ) % (literals(ms), literals(xs))
    return label("modulo-" + kind, sound), text + "\n" + program


def family_to_nat(rng):
    op = rng.choice(["+", "*", "<<"])
    sound = rng.random() < 0.5
    if op == "+":
        constant = rng.randint(1, 1000)
        top = WORD - 1 - constant
        body = "u.toNat + %d" % constant
    elif op == "*":
        constant = rng.randint(2, 50)
        top = (WORD - 1) // constant
        body = "u.toNat * %d" % constant
    else:
        constant = rng.randint(1, 20)
        top = (WORD - 1) >> constant
        body = "u.toNat <<< %d" % constant
    guard = top if sound else top + 1
    form = rng.choice(["le", "early"])
    if form == "le":
        text = "def f (u : UInt64) : Nat := if u ≤ %d then %s else 0\n" % (guard, body)
    else:
        text = "def f (u : UInt64) : Nat := Id.run do\n  if u > %d then return 0\n  return %s\n" % (guard, body)
    values = sorted({v for v in (0, 1, max(guard - 1, 0), guard, guard + 1, WORD - 1) if 0 <= v < WORD})
    return label("tonat-" + op, sound), text + "\n" + main_one(values, "u", "UInt64")


def family_growth(rng):
    factor = rng.choice([2, 2, 3, 5, 10])
    addend = rng.choice([0, 0, 1])
    value, rounds = 1, 0
    while value * factor + addend < WORD:
        value = value * factor + addend
        rounds += 1
    sound = rng.random() < 0.5
    limit = rounds if sound else rounds + 1
    update = "s := s * %d" % factor + (" + %d" % addend if addend else "")
    form = rng.choice(["for", "while"])
    if form == "for":
        text = ("def f (m : Nat) : Nat := Id.run do\n  let mut s := 1\n  if m ≤ %d then\n    for _ in [0:m] do\n      %s\n  return s\n") % (limit, update)
    else:
        text = ("def f (m : Nat) : Nat := Id.run do\n  let mut s := 1\n  let mut i := 0\n  if m ≤ %d then\n    while i < m do\n      %s\n      i := i + 1\n  return s\n") % (limit, update)
    return label("growth-" + form, sound), text + "\n" + main_one(list(range(0, limit + 3)))


def family_truncation(rng):
    kind = rng.choice(["last", "prev", "gap"])
    sound = rng.random() < 0.5
    head = "def f (n : Nat) : Nat := Id.run do\n"
    if kind == "last":
        guard = "0 < n ∧ n ≤ 50" if sound else "n ≤ 50"
        text = head + "  let a : Array Nat := Array.replicate n 5\n  if %s then return a[n - 1]!\n  return 0\n" % guard
    elif kind == "prev":
        guard = "1 ≤ i ∧ i < a.size" if sound else "i < a.size"
        text = head + "  let a : Array Nat := Array.replicate 20 5\n  let i := n\n  if %s then return a[i - 1]! + a[i]!\n  return 0\n" % guard
    else:
        guard = "x ≥ y ∧ x - y < 8" if sound else "x ≤ y + 1 ∧ x - y < 8"
        text = head + "  let a : Array Nat := Array.replicate 8 5\n  let x := n\n  let y := 7\n  if x ≤ 100 then\n    if %s then return a[x - y]!\n  return 0\n" % guard
    return label("truncation-" + kind, sound), text + "\n" + main_one(list(range(0, 24)), "n")


def family_shift(rng):
    amount = rng.randint(1, 40)
    sound = rng.random() < 0.5
    top = (WORD - 1) >> amount
    x_guard = top if sound else top + 1
    text = "def f (x : Nat) (k : Nat) : Nat :=\n  if x ≤ %d ∧ k ≤ %d then x <<< k else 0\n" % (x_guard, amount)
    xs = sorted({0, 1, max(x_guard - 1, 0), x_guard})
    ks = sorted({0, 1, max(amount - 1, 0), amount})
    return label("shift", sound), text + "\n" + main_two(xs, ks, "k")


FAMILIES = [
    family_nat, family_nat, family_index, family_loop, family_mask,
    family_modulo, family_to_nat, family_growth, family_truncation, family_shift,
]


def generate(seed):
    rng = random.Random(seed)
    for _ in range(50):
        made = rng.choice(FAMILIES)(rng)
        if made:
            return made
    return None


def execute(command, timeout=10):
    try:
        done = subprocess.run(command, capture_output=True, timeout=timeout)
        return done.returncode, done.stdout, done.stderr
    except subprocess.TimeoutExpired:
        return -999, b"", b"timeout"


class Setup:
    leanc = ""
    include = []


def check(seed):
    folder = tempfile.mkdtemp(prefix="provefuzz")
    try:
        return run_check(seed, folder)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def run_check(seed, folder):
    made = generate(seed)
    if made is None:
        return seed, "skipped", None, None
    name, program = made
    source = os.path.join(folder, "p.lean")
    with open(source, "w") as handle:
        handle.write(program)
    builds = {}
    for mode, flags in (("default", []), ("keep", ["--keep-checks"])):
        binary = os.path.join(folder, "p_" + mode)
        code, _, err = execute([Setup.leanc, "-v"] + flags + Setup.include + ["-o", binary, source])
        builds[mode] = (code, err.decode(errors="replace"), binary)
    if builds["default"][0] != 0 and builds["keep"][0] != 0:
        return seed, "invalid", name, program
    if builds["default"][0] != builds["keep"][0]:
        return seed, "compile-mismatch", name, program
    first = execute([builds["default"][2]])
    second = execute([builds["keep"][2]])
    proven = re.findall(r"proven never to fail: (\d+) of (\d+)", builds["default"][1])
    totals = (sum(int(a) for a, _ in proven), sum(int(b) for _, b in proven))
    if first[0] != second[0] or first[1] != second[1]:
        report = "default: exit %s\n%s\nkeep-checks: exit %s\n%s\n%s" % (
            first[0], first[1][-400:].decode(errors="replace"),
            second[0], second[1][-400:].decode(errors="replace"),
            second[2][:200].decode(errors="replace"))
        return seed, "mismatch", name, (program, report)
    return seed, "agree", name, (totals, first[0])


def main():
    parser = argparse.ArgumentParser(description="differential fuzzer for the leanc prover")
    parser.add_argument("--repo", required=True, help="path to a lean-Solana-client checkout with leanc built")
    parser.add_argument("--leanc", help="compiler to test (default: REPO/build/leanc)")
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--workers", type=int, default=os.cpu_count() or 2)
    parser.add_argument("--out", default="prover-fuzz-out")
    args = parser.parse_args()

    Setup.leanc = args.leanc or os.path.join(args.repo, "build", "leanc")
    Setup.include = ["-I", os.path.join(args.repo, "rt"), "-I", os.path.join(args.repo, "lib")]
    if not os.path.exists(Setup.leanc):
        sys.exit("compiler not found: %s" % Setup.leanc)

    tally = Counter()
    proof = {"sound": [0, 0], "edge": [0, 0]}
    found = []
    seeds = range(args.seed, args.seed + args.count)
    with Pool(args.workers, initializer=_inherit, initargs=(Setup.leanc, Setup.include)) as pool:
        for seed, kind, name, extra in pool.imap_unordered(check, seeds, chunksize=16):
            tally[kind] += 1
            if kind == "agree":
                side = name.rsplit("-", 1)[1]
                proof[side][0] += extra[0][0]
                proof[side][1] += extra[0][1]
            elif kind in ("mismatch", "compile-mismatch"):
                found.append((seed, kind, name, extra))

    print("programs checked: %d" % sum(tally[k] for k in ("agree", "mismatch", "compile-mismatch")))
    for kind in ("agree", "mismatch", "compile-mismatch", "invalid", "skipped"):
        print("  %-17s %d" % (kind, tally[kind]))
    for side, (done, total) in proof.items():
        if total:
            print("checks proven away in %s programs: %d of %d (%.0f%%)" % (side, done, total, 100.0 * done / total))
    if found:
        os.makedirs(args.out, exist_ok=True)
        for seed, kind, name, extra in found:
            program, report = extra if isinstance(extra, tuple) else (extra, kind)
            base = os.path.join(args.out, "%s-%d" % (name, seed))
            with open(base + ".lean", "w") as handle:
                handle.write(program)
            with open(base + ".txt", "w") as handle:
                handle.write(report)
        print("wrote %d programs to %s" % (len(found), args.out))
    return 1 if found else 0


def _inherit(leanc, include):
    Setup.leanc = leanc
    Setup.include = include


if __name__ == "__main__":
    sys.exit(main())

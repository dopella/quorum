#!/usr/bin/env bash
set -euo pipefail

repo=${1:?usage: mutation-check.sh PATH_TO_LEAN_SOLANA_CLIENT [COUNT]}
count=${2:-3000}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp -r "$repo" "$work/mutant"
python3 - "$work/mutant/leanc/prove.c" <<'PY'
import sys
path = sys.argv[1]
text = open(path).read()
old = "bool fits = ok && (lub(&r) <= max || (nat && below(r, max)));"
if old not in text:
    sys.exit("the prover source changed; update the mutation in this script")
open(path, "w").write(text.replace(old, "bool fits = ok;"))
PY

make -C "$work/mutant" build/leanc-c >/dev/null 2>&1

if python3 "$here/fuzz.py" --repo "$work/mutant" --leanc "$work/mutant/build/leanc-c" \
    --count "$count" --out "$work/out"; then
  echo "control failed: the planted bug was not detected" >&2
  exit 1
fi
echo "control passed: the planted bug was detected"

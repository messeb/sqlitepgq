#!/bin/sh
# Full suite. Writes tests/REPORT.md:
#   difftest.py     corpus (DuckPGQ / documented / brute-force oracles) x engines default, cte, csr
#   robustness.py   phase-1: data mutation (CSR cache), API checks, parser fuzz
#   robustness2.py  phase-2: plan cache invalidation, streaming / LIMIT, per-connection engine isolation
#   fuzz2.py        phase-2: grammar-aware differential fuzzing of selectors / modes / cheapest paths
set -u
cd "$(dirname "$0")"
[ -x .venv/bin/python ] || { python3 -m venv .venv && .venv/bin/pip install -q -r requirements.txt; }
# shared machine: every heavy step runs under /tmp/pgq-heavy.lock (one heavy job at a time);
# memory guards live in the harness (PRAGMA hard_heap_limit, pgq max_paths, row cap, oracle budgets)
H=./heavy.sh
$H .venv/bin/python test_oracle.py || exit 1
$H .venv/bin/python difftest.py "$@"; a=$?
$H .venv/bin/python robustness.py; b=$?
$H .venv/bin/python robustness2.py; c=$?
$H .venv/bin/python fuzz2.py --n "${FUZZ_N:-3000}"; d=$?
echo "exit codes: difftest=$a robustness=$b robustness2=$c fuzz2=$d"
[ $a -eq 0 ] && [ $b -eq 0 ] && [ $c -eq 0 ] && [ $d -eq 0 ]

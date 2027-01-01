# Test plan – phase 2 (owner: test_harness_builder)

Scope: extend `tests/` for the phase-2 core features: `ALL SHORTEST`, `SHORTEST k` / `ANY k` / `ANY`,
path modes `TRAIL` / `ACYCLIC` / `SIMPLE`, weighted / cheapest paths, plan cache, streaming results,
per-connection engine setting. `crates/` and `bench/` are not edited; bugs go to `/root/core_extension_builder`
with minimal repros.

## 1. Oracles

| Feature | Oracle | Why |
|--|--|--|
| Phase-1 features | DuckDB + duckpgq (unchanged) | reference implementation |
| `ALL SHORTEST`, `SHORTEST k`, `ANY k`, `TRAIL`, `ACYCLIC`, `SIMPLE`, cheapest | `tests/pathoracle.py`: brute-force path enumerator in Python (networkx for Dijkstra cross-check) | released duckpgq rejects all of these (`Not implemented Error` / parser error, checked 2026-12-31) |
| Any of the above that DuckPGQ accepts in the future | DuckPGQ first, brute force second | harness tries DuckPGQ, falls back automatically |

The brute-force oracle enumerates every walk up to a length bound from the parsed pattern's source set, then filters
by path mode (TRAIL = no repeated edge, ACYCLIC = no repeated vertex, SIMPLE = no repeated vertex except
first = last), then applies the selector per (source, destination) partition:
- `ALL SHORTEST`: all paths of the minimum length in the partition;
- `ANY SHORTEST`: one path of minimum length (only length / endpoints compared);
- `SHORTEST k`: the k shortest paths (compare the multiset of lengths per partition, since ties are non-deterministic);
- `ANY k` / `ANY`: k (1) arbitrary paths: compare row count per partition and validate each returned path
  (it must exist, satisfy the mode and the bounds);
- no selector + restrictive mode (`TRAIL` etc.): all qualifying paths, one row per path (bag semantics, per SQL/PGQ).
- cheapest: minimal sum of the cost expression; cross-checked with `networkx.dijkstra` for non-negative weights.

Paths returned by SQLitePGQ (`vertices(p)`, `edges(p)`, rowids) are validated structurally against the base
tables instead of compared by value, so non-deterministic tie breaking is allowed.

Oracle cases live in `tests/corpus/paths.pgq` with a `-- oracle: brute` header and a machine-readable spec of
the pattern (source filter, edge table, direction, bounds, mode, selector, cost column) so the oracle does not
need a PGQ parser.

## 2. Corpus additions

- Weighted graph `wgraph` (`corpus/weighted.sql`): ~12 vertices, directed edges with integer and real weights,
  parallel edges with different weights, a zero-weight edge, a self-loop, a cycle, two equal-cost alternatives,
  and a case where the cheapest path is longer in hops than the shortest one.
- For every new feature: at least 3 cases (directed, undirected, with element `WHERE`, with bounds), on `snb`,
  `wgraph` and `rnd`.
- Error cases: `SHORTEST 0`, negative weights (if rejected), `TRAIL` with an unbounded quantifier where the
  result would be infinite (should be accepted: TRAIL/ACYCLIC terminate), unknown cost column, mode on a
  non-quantified pattern.

## 3. Robustness (`tests/robustness.py`)

1. Plan cache invalidation:
   - DDL: `CREATE OR REPLACE PROPERTY GRAPH` with a different label/edge table, `DROP` + re-create,
     `ALTER TABLE ADD COLUMN`, `DROP TABLE` of a base table (must error, not use stale plan),
     renaming a column used in `COLUMNS`.
   - data: INSERT/UPDATE/DELETE between identical queries, through a second connection to the same file
     (`data_version` path), and inside an open transaction.
   - same query text on two graphs with the same name in two databases.
2. Streaming:
   - `LIMIT 1` / `LIMIT 10` on a large result (100k+ rows, e.g. all-pairs on a 2k-vertex graph) must be fast
     (time budget relative to the full scan) and return correct prefixes;
   - early stop by closing the cursor after a few rows, then reusing the connection;
   - full large result equals the non-streaming count; interleaving two open cursors on the same connection;
   - modifying base tables while a cursor is open (must not crash).
3. Engine setting isolation: two connections in one process, set `cte` on one and `csr` on the other, verify
   each with `pgq_engine()` and with `pgq_to_sql` output; results identical; a third connection gets the default;
   threads using separate connections concurrently.
4. Every corpus case run under each engine (`cte`, `csr`, `auto`) via the per-connection setting.

## 4. Fuzzing

Grammar-aware fuzzer: generates random patterns from the extended grammar (selectors, k values incl. 0 and huge,
path modes, quantifiers, directions, cost clauses, nested parentheses), plus byte-level mutations of corpus cases.
Runs in the crash-isolating child process. Valid generated queries on small graphs are also checked against the
brute-force oracle (differential fuzzing), not only for crashes. Target: 5k queries per run, 0 crashes, 0
mismatches.

## 5. Process

1. Write oracle + corpus + robustness tests before the features land (cases show `ERROR` until implemented).
2. Re-run `tests/run_all.sh` whenever `target/release/libsqlitepgq.dylib` changes; update `tests/REPORT.md`.
3. Each bug: minimal repro (graph DDL + query + expected vs actual) to `/root/core_extension_builder`.
4. Final summary to `/root`.

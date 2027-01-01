# tests/

- `corpus/` – DuckPGQ documentation examples as differential test cases
  - `social.sql` + `social.graph.sql` – small SNB-like social graph (`snb`)
  - `school.sql` + `school.graph.sql` – the `school` graph from duckpgq.org Pattern Matching docs
  - `queries.pgq` – cases (`-- name/graph/tags/source` headers + text inside `GRAPH_TABLE(...)`)
- `difftest.py` – runs each case on DuckDB+duckpgq and SQLite+sqlitepgq, compares sorted result sets, writes `REPORT.md`

```sh
python3 -m venv tests/.venv && tests/.venv/bin/pip install -r tests/requirements.txt
cargo build --release            # produces target/release/libsqlitepgq.dylib
tests/.venv/bin/python tests/difftest.py [-v] [--filter q0] [--ext path/to/lib]
```
Exit code is 0 only if every case is PASS (or REF-ERROR = rejected by DuckPGQ itself).

Full suite (corpus + robustness: data-mutation/cache invalidation, vtab/API, parser fuzz): `tests/run_all.sh`.
Corpus headers: `-- expect-error: true` (must be rejected), `-- ref-query:` (alternative DuckPGQ query for
SQLitePGQ extensions such as unbounded `+` without ANY SHORTEST), `-- expect:` (doc/hand oracle when the released
duckpgq rejects a documented feature).

## Phase 2 (path selectors, modes, cheapest paths, cache, streaming, engine setting)

| File | What it does |
|---|---|
| `corpus/weighted.sql`, `corpus/weighted.graph.sql` | Weighted graph `wgraph` (`City` A..M, `Road(src, dst, w, toll)`, `LABEL Road COST w`). It includes ties, parallel edges, a zero-cost self-loop B->B and an isolated vertex. |
| `corpus/paths.pgq` | p01–p21: ALL SHORTEST, SHORTEST k, ANY k, SHORTEST k GROUPS, TRAIL / ACYCLIC / SIMPLE. Checked by the brute-force oracle (`-- spec:` JSON). |
| `corpus/weighted.pgq` | w01–w14: COST, ANY/ALL CHEAPEST, CHEAPEST k, `path_cost`, plus x10–x18 expected-error cases. |
| `pathoracle.py` | Brute-force path enumerator (pruned DFS, product-state BFS/Dijkstra, iterative deepening for k-selectors). Validates each returned path. Memory guards: `PGQ_ORACLE_MAX_PATHS` (200k) and `PGQ_ORACLE_MAX_STEPS` (3M). |
| `test_oracle.py` | Cross-checks the oracle against networkx. |
| `robustness2.py` | 35 checks, each in its own process: plan-cache invalidation after DDL, DML and ROLLBACK; streaming with LIMIT and early stop on a 3000-vertex graph; per-connection engine and `max_paths` isolation. `stream_limit_quantified[cte]` is informational, because the CTE engine materialises by design. |
| `fuzz2.py` | Grammar plus mutation fuzzer for selectors, modes, PATH/PATHS, COST and bounds on all graphs and all three engines, compared with the oracle (`--n`, `--seed`). |
| `heavy.sh` | Runs a command under the shared `/tmp/pgq-heavy.lock` (one heavy job at a time on this machine). |

Memory guards on the SQLite worker (`difftest.py`): `PRAGMA hard_heap_limit` (`DIFFTEST_HEAP_LIMIT`, 1 GiB; 768 MiB in fuzz2), `DIFFTEST_MAX_PATHS` (sets `pgq_config('max_paths')`; 100k in fuzz2) and a result row cap `DIFFTEST_MAX_ROWS`. `run_all.sh` runs every step through `heavy.sh`; set `FUZZ_N` to change the fuzz size.

Engines: `difftest.py --engines default,cte,csr` builds the per-engine matrix in REPORT.md. N/A-ENGINE marks documented cte limitations (unbounded WALK with k-selectors, CHEAPEST k or ALL SHORTEST is CSR-only).

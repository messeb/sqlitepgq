# Phase 2 plan: core extension (parser, planner, sqlitepgq)

Owner: core_extension_builder. pgq-csr algorithms: csr_bench_builder (API in `phase2-csr.md`). Tests: test_harness_builder. Code structure: coordinate with ddd_architect before moving files.

## 1. Surface syntax

```
MATCH [p =] [selector] [mode [PATH|PATHS]] pattern
selector := ANY SHORTEST | ALL SHORTEST | ANY [k] | ALL | SHORTEST k [GROUP|GROUPS]
          | ANY CHEAPEST | ALL CHEAPEST | CHEAPEST k
mode     := WALK | TRAIL | ACYCLIC | SIMPLE
edge     := -[v:L WHERE cond COST expr]->      -- per-pattern cost override
DDL      := ... EDGE TABLES (t SOURCE ... DESTINATION ... [LABEL l] [COST column])
```

Output functions: `path_length(p)`, `path_cost(p)` (new), `vertices(p)`, `edges(p)`, `element_id(p)`.

### Semantics

| Selector / mode | Rows |
|--|--|
| none or ALL + WALK | one row per (source, destination) pair, shortest length (DuckPGQ-compatible, unchanged) |
| none or ALL + TRAIL/ACYCLIC/SIMPLE | one row per path (bag) |
| ANY SHORTEST, ANY, ANY CHEAPEST | one path per (source, destination) partition |
| ALL SHORTEST, ALL CHEAPEST | every path tied at the minimum length / cost per partition |
| SHORTEST k, ANY k, CHEAPEST k | up to k paths per partition, ordered by length (or cost), deterministic tie-break |
| SHORTEST k GROUPS | all paths whose length is among the k smallest distinct lengths |

- Mode: TRAIL = no repeated edge (undirected edges count once in either direction). ACYCLIC = no repeated vertex. SIMPLE = ACYCLIC, except the last vertex may equal the first.
- Scope: the mode applies inside the quantified segment (including its endpoints) and among the fixed elements of the same path pattern. It does not apply between fixed elements and the segment interior (documented limit).
- Non-default selectors and modes need at most one quantified edge per path pattern. A selector on a pattern without a quantified edge partitions by the pattern's endpoints (window function over the join).
- Cost: the per-pattern `COST expr` if given, otherwise the edge table's DDL `COST` column. Using path_cost/CHEAPEST without either is an error. Negative or NULL costs are an error.
- `max_paths` (per connection, default 1,000,000) bounds enumeration output; exceeding it is an error rather than a silent truncation.

## 2. Execution

### Engines per case

| Case | CTE (`engine=cte`) | CSR (`auto` default) |
|--|--|--|
| WALK pairs, ANY SHORTEST | existing | `pgq_bfs` (existing) |
| ALL SHORTEST WALK | bounded max only: enumerate with distance pruning | `all_shortest_walks` |
| SHORTEST k / ANY k WALK | bounded only: enumerate + `row_number()` | `k_shortest_walks` |
| TRAIL/ACYCLIC/SIMPLE (any selector) | enumerate with a JSON guard + window selection | `enumerate_paths` + selection in Rust |
| ANY/ALL CHEAPEST, CHEAPEST k | bounded max, or non-walk mode: enumerate + window by cost; unbounded WALK ANY CHEAPEST = ACYCLIC enumeration (exact for weights >= 0, min <= 1) | Dijkstra (`cheapest_*`), `k_shortest_*(weighted)`, enumeration for bounded ALL CHEAPEST |

`auto` routes every new selector and mode to CSR. CTE is the portable fallback and the cross-check oracle in tests.

### New table-valued function

`pgq_paths(edge_sql, source, min, max, mode, selector, k, want_paths, id_div)` with columns `d, len, cost, vertices, edges` and `d = ?` pushdown. `edge_sql` returns `(src, dst, edge_id, cost?)`. The CSR cache keys on edge_sql and stores weights plus edge keys (the edge id for TRAIL identity).

## 3. Engine work

1. **Per-connection state** `ConnState { id, engine, max_paths, plan_cache, stats }` in an `Arc`. Function closures and vtab aux hold clones, so it is dropped when the connection closes (SQLite destroys functions and modules), and that clears the connection's CSR cache. No global map keyed by db pointer, so no pointer-reuse bugs. `pgq_engine(x)` and `pgq_config(k, v)` are per connection; SQLITEPGQ_ENGINE seeds the default.
2. **Plan cache**, per connection: key (graph lc, query text, engine), validated by (schema_version, catalog rev). The catalog rev lives in `_pgq_meta(key='rev')` and is bumped by every create/drop, so other connections see it. Value: `Arc<Plan>` plus the wrapped SQL for json/table. LRU-bounded (256). Exposed through `pgq_cache_stats()` and `pgq_cache_clear()`.
3. **Streaming**: a cursor owns a raw `sqlite3_stmt` prepared with `sqlite3_prepare_v3`. `xFilter` binds and steps once, `xNext` steps, `xColumn` passes `sqlite3_column_value` through with `sqlite3_result_value`, and the statement is finalized on drop or re-filter. No Vec materialization for graph_table / graph_table_json.
4. **Output path speedup**: pass values through without converting to `Value`. Path helpers return JSON with subtype 'J' (`SQLITE_RESULT_SUBTYPE`), so `json_object` embeds them without the `json()` re-parse. pgq_bfs/pgq_paths write JSON straight into one reused String, and the CSR edge-query result is cached.

## 4. Order of work

1. Engine: ConnState, plan cache, streaming cursor, output speedups (independent of pgq-csr).
2. Parser: CHEAPEST selectors, PATH/PATHS, edge `COST expr`, DDL `COST col`.
3. Catalog: `cost` column on `_pgq_edge` (added by ALTER TABLE if missing), `_pgq_meta` rev.
4. Planner: a generalized quantified segment (mode, selector, cost) for CTE and CSR. Fixed-pattern modes become pairwise distinctness conditions; fixed-pattern selectors become window functions.
5. sqlitepgq `pgq_paths` on top of pgq-csr once its API lands.
6. Tests: parser and planner units, golden tests for every selector and mode under both engines (CTE vs CSR agreement), difftest green. Docs: README, FEATURES.

## 5. As built (deviations from the plan above)

- `pgq_paths` has a 10th argument, `edge_div`. With several edge tables, edge ids are encoded as `rowid * n + j` (unique for TRAIL), and `edges(p)` decodes them back to rowids.
- Streaming uses `sqlite3_prepare_v2` and converts columns to `ValueRef`, borrowing (not copying) text and blobs. JSON columns are still re-tagged with `json()` in the wrapper, because subtypes do not survive the subquery.
- Fixed-pattern selectors: only `ALL`, `ALL SHORTEST` and `SHORTEST k GROUPS` are accepted (they are no-ops when every path has the same length). The others need a quantified edge (`{1,1}`).
- Plans and CSR graphs built inside an open transaction are not cached (ROLLBACK safety, reported by test_harness_builder).
- An undirected quantified step traverses a self-loop once.
- `auto` sends every selector, mode or cost to `csr`. Under `cte`, an unbounded WALK with a non-ANY selector is an error.

## 6. Key-space CSR for key-only destinations (implemented)

Proposed by csr_bench_builder (4-hop JSON reach: csr was 3.0x faster than cte, and 80% of the csr time went to random rowid seeks joining `b`). Implemented by ddd_architect in `pgq-planner/src/render.rs` (`keyspace_candidates`, `TARGETS_MARKER`) and `sqlitepgq/src/infrastructure/csr_cache.rs` (`CsrEntry::targets`).

When a CSR-evaluated quantified edge's destination `b` is used only through its rowid key, the plan emits `_qN.d` for `b.id`, for `element_id(b)` and for path vertices, and drops the join `person AS b ... b.rowid = _qN.d`. A filter `b.id = 7` becomes `_qN.d = 7`, which is pushed into the vtab as the target.

Eligibility:
- one vertex table whose key is the rowid (`INTEGER PRIMARY KEY`), referenced by both edge ends, and one edge table;
- a directed step (`->` / `<-`), not optional, no label mask, WALK pattern modes;
- the engine choice for the edge is CSR (pgq_bfs or pgq_paths), so the CTE engine is unchanged;
- `b` occurs in no other pattern position.

Whether `b` is used only by its key is decided by a strict render: any other property, `b.*`, or a non-key element filter raises `KEYSPACE_MISS`, and the combo is re-rendered with the normal join. `Options::keyspace` (default on) disables the optimisation.

Deviations from the proposal:
- Rowid keys only. An explicit KEY is not guaranteed unique, and the rowid seek is the cost being removed.
- No `IN (SELECT k FROM v)` edge filters. They change semantics when DML breaks the CREATE-time edge-completeness invariant: traversal through a deleted intermediate vertex would stop. They also cost 300 ms per CSR build under `temp_store=FILE`. Instead, the planner appends `\n-- pgq:targets SELECT rowid FROM v` (an SQL comment) to the edge query. The CSR builder loads that rowid set once per cached CSR, and both vtabs drop result rows whose `d` is not in it. This is exactly what the omitted join did. It is covered by the golden test `keyspace_matches_cte_with_dangling_keys`.

Measured (bench/ext_bench.py, 100k vertices / 1M edges, warm, cte/csr):

| reach | before | after |
|---|---|---|
| json k=4 | 13.61 / 4.48 ms = 3.0x | 13.30 / 2.87 ms = 4.6x |
| json k=6 | 427 / 46.9 ms = 9.1x | 410 / 31.2 ms = 13.2x |
| sql k=4 | 11.24 / 2.05 ms = 5.5x | 11.49 / 0.64 ms = 17.9x |
| sql k=6 | 398 / 23.2 ms = 17.1x | 400 / 7.7 ms = 51.9x |

Cold CSR builds are unchanged at about 165 ms. In JSON mode the 8-10x estimate was not reached at 4 hops: csr time fell 36%, but the remaining cost is per-row JSON materialisation in `graph_table_json`, not the join. In ext_bench2.py the path-selector results are unchanged (agree=True everywhere) and streaming reach {1,6} csr full fell from 49.5 to 33.2 ms.

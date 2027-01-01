# M6 results: CSR vs recursive CTE

Same graph, same 5 start vertices and sp targets as `bench/baseline.md`
(100,000 persons, 1,000,000 `knows` edges, Apple M-series, SQLite 3.55.0).

## Part 1: pure-Rust `pgq-csr` (no extension overhead)

Run: `cargo run --release --manifest-path bench/csr-bench/Cargo.toml`
(loads `knows` via rusqlite, builds the CSR, then times each traversal, median of 5 starts, 20 reps each).

One-time cost: reading 1M edges from SQLite 47 ms + CSR build 37 ms = about 84 ms; CSR memory 11.3 MiB.

| hops | CTE reach_union (ms) | CSR `bfs` (ms) | speedup | CTE sp_union (ms) | CSR `shortest_path` (ms) | speedup | reached |
|--|--|--|--|--|--|--|--|
| 1 | 0.0 | 0.000 | - | 0.0 | 0.19 | - | 10 |
| 2 | 0.1 | 0.001 | ~100x | 0.1 | 0.17 | <1x | 117 |
| 3 | 0.8 | 0.008 | ~100x | 0.6 | 0.17 | 3.5x | 1,122 |
| 4 | 9.8 | 0.069 | 142x | 7.0 | 0.16 | 44x | 9,943 |
| 5 | 84.1 | 0.72 | 117x | 66.5 | 0.17 | 390x | 57,649 |
| 6 | 371.7 | 2.15 | 173x | 357.9 | 0.16 | 2,200x | 98,940 |

Reached-vertex counts are identical to the CTE results (correctness check).
`shortest_path` is an unbounded BFS with early exit at the target, so its cost is flat.
`bfs_walk` (walk-level sets, the exact CTE `UNION` semantics) runs in 0.03 / 0.42 / 2.2 ms at 4 / 5 / 6 hops.

### Takeaways for the planner
- With a warm CSR cache the goal (>= 5x at >= 4 hops) is met by two orders of magnitude.
- A cold build (about 84 ms) is more than a single 4-hop CTE (10 ms) costs, but less than a 5–6-hop one.
  So the CSR must be cached across queries (invalidate on `data_version`), and the CTE is
  the better choice for a one-off query with <= 4 hops when no CSR is cached.

## Part 2: through the extension

Run: `cargo build --release && python3 bench/ext_bench.py` (writes `bench/ext_results.json`).
It uses a copy of `social.db` with graph `social` (person / knows) and the same 5 start vertices and targets as the baseline.
The engine is passed as the 3rd argument of `graph_table_json`.

- cold: a fresh connection, first query. For csr this includes reading the edges and building the CSR (about 140 ms).
- warm: the median of 3 more runs on the same connection (CSR cached).
- json: the query runs end to end through `graph_table_json` (one JSON object per row) and `count(*)` is taken over that output.
- sql: the engine's generated SQL (`pgq_to_sql(..., engine)`) runs with `count(*)`, so there is no JSON row encoding. This isolates the engine itself.
- Cells are median ms over the 5 starts. Row counts are identical for both engines in every case (the script asserts this).

Reach queries use `MATCH p = (a:Person WHERE a.id = S)-[k:Knows]->{1,k}(b:Person) COLUMNS (b.id, path_length(p))`.
They follow DuckPGQ walk semantics: one row per destination at its shortest qualifying walk. Counts are 1 higher than the
M0 CTE where the source lies on a cycle.

### Reachability {1,k}

| hops | rows | cte json cold / warm | csr json cold / warm | warm speedup json | cte sql warm | csr sql warm | warm speedup sql |
|--|--|--|--|--|--|--|--|
| 1 | 10 | 0.2 / 0.08 | 140 / 0.07 | 1.1x | 0.05 | 0.08 | 0.6x |
| 2 | 117 | 0.3 / 0.18 | 140 / 0.12 | 1.5x | 0.16 | 0.09 | 1.8x |
| 3 | 1,122 | 2.0 / 1.58 | 140 / 0.58 | 2.7x | 1.28 | 0.31 | 4.1x |
| 4 | 9,943 | 14.5 / 14.4 | 144 / 4.8 | 3.0x | 12.8 | 2.10 | 6.1x |
| 5 | 57,650 | 108 / 109 | 171 / 29.0 | 3.7x | 96.8 | 13.4 | 7.2x |
| 6 | 98,941 | 450 / 432 | 190 / 49.4 | 8.7x | 409 | 23.8 | 17x |

### ANY SHORTEST to a pinned target

`MATCH p = ANY SHORTEST (a:Person WHERE a.id = S)-[k:Knows]->{1,k}(b:Person WHERE b.id = T) COLUMNS (path_length(p), vertices(p))`.
For csr, the pinned `b` is pushed into `pgq_bfs`, which stops the BFS as soon as T is reached.

| pattern | cte json cold / warm | csr json cold / warm | warm speedup |
|--|--|--|--|
| `->{1,4}` (1 of 5 pairs reachable) | 11.6 / 11.3 | 140 / 0.13 | 87x |
| `->{1,6}` (all 5 reachable, len 4–6) | 1,319 / 1,317 | 141 / 0.33 | ~4,000x |
| `->+` (unbounded) | > 30 s (timeout) | 140 / 0.30 | > 100,000x |

The sql mode gives the same picture: `{1,6}` takes 1,406 ms on cte and 0.38 ms on csr.

### Verdict on the M6 goal (>= 5x at >= 4 hops)

- Met for ANY SHORTEST: 87x at 4 hops and about 4,000x at 6 hops. Unbounded `->+` is only practical on CSR.
- Met at the engine level for reachability: 6.1x / 7.2x / 17x at 4 / 5 / 6 hops in sql mode.
- Not yet met end to end for reachability at 4–5 hops: the json mode gives 3.0x / 3.7x, and 8.7x at 6 hops. The BFS itself is not
  the bottleneck: `pgq_bfs` alone takes 0.19 ms at 4 hops and 4.7 ms at 6 hops. Most of the time goes to work both engines share:
  joining `person` for every result row, materializing rows in the virtual table, and building JSON objects. Faster output
  (streaming rows instead of a `Vec<Vec<Value>>`, cheaper JSON building, skipping the `b` join when only `b.id` is projected) is the
  next lever.
- Cold start: the CSR build costs about 140 ms per connection and edge query. For a one-off query with <= 5 hops on a fresh connection, the CTE
  is faster. `auto` should prefer the CTE for short bounded quantifiers unless a CSR is already cached, and always
  use the CSR for ANY SHORTEST and unbounded quantifiers.

## Phase 2: path selectors, modes, cheapest paths, plan cache, streaming

Same machine (Apple M4 Pro), data (100k persons, 1M `knows` edges, seed 42) and 5 start/target pairs as above.
Weighted queries use a deterministic weight in 1..10 (`knows.w = ((src*7919 + dst*104729) % 10) + 1` for the
extension, splitmix64 of the edge ordinal for pure Rust). All timings are medians over the 5 pairs.

Reproduce (each run takes `/tmp/pgq-heavy.lock`, so heavy jobs never overlap):

```
cargo run --release --manifest-path bench/csr-bench/Cargo.toml --bin phase2   # pure Rust
python3 bench/ext_bench2.py        # extension: selectors/modes/cheapest, plan cache, streaming -> ext_results2.json
python3 bench/ext_bench.py --reps 5   # reachability + ANY SHORTEST rerun -> ext_results.json
```

Memory: `ext_bench2.py` runs every (case, engine) in its own subprocess with `PRAGMA hard_heap_limit` = 1 GiB,
`temp_store = FILE` and the default `max_paths` = 1,000,000. It records peak RSS per case: at most 101 MB for cte
and 484 MB for csr, where about 260 MB of that is the cached 1M-edge CSR plus the Python process.

The tables below come from the first phase 2 run. A rerun on the post-refactor build (pgq-csr split into
csr/searcher/error/hash modules, R6) agrees within ±15% on every row, and all cases still agree between engines.
`bench/ext_results2.json` holds the rerun.

### Pure-Rust `pgq-csr` (no SQL)

`csr-bench --bin phase2` (build 40 ms, attaching weights 4 ms):

| operation | median ms | median rows |
|--|--|--|
| Dijkstra a->b (weights 1..10) | 0.171 | 6 |
| Dijkstra single-source, all vertices | 19.977 | 99950 |
| Dijkstra single-source, cost <= 10 | 0.069 | 627 |
| BFS shortest a->b (reference) | 0.201 | 6 |
| ALL SHORTEST a->b: count only | 0.976 | 3 |
| ALL SHORTEST a->b: enumerate all | 1.168 | 3 |
| ALL SHORTEST a->b: first 10 | 1.027 | 3 |
| ALL SHORTEST from a, {1,3}, all dsts | 0.142 | 1159 |
| k shortest walks a->b, k=1 (hops) | 0.038 | 1 |
| Yen k shortest paths a->b, k=1 (hops) | 0.034 | 1 |
| k shortest walks a->b, k=10 (hops) | 10.871 | 10 |
| Yen k shortest paths a->b, k=10 (hops) | 11.037 | 10 |
| Yen k=10 a->b (weights) | 25.020 | 10 |
| k shortest walks k=10 a->b (weights) | 24.050 | 10 |
| TRAIL enumerate from a, {1,2} | 0.012 | 117 |
| TRAIL enumerate from a, {1,3} | 0.064 | 1161 |
| TRAIL enumerate from a, {1,4} | 0.495 | 11523 |
| TRAIL a->b {1,6} (target pruning) | 1.679 | 8 |
| ACYCLIC enumerate from a, {1,2} | 0.010 | 117 |
| ACYCLIC enumerate from a, {1,3} | 0.042 | 1161 |
| ACYCLIC enumerate from a, {1,4} | 0.406 | 11522 |
| ACYCLIC a->b {1,6} (target pruning) | 1.657 | 8 |
| SIMPLE enumerate from a, {1,2} | 0.009 | 117 |
| SIMPLE enumerate from a, {1,3} | 0.042 | 1161 |
| SIMPLE enumerate from a, {1,4} | 0.388 | 11522 |
| SIMPLE a->b {1,6} (target pruning) | 1.728 | 8 |
| paths(): ACYCLIC AnyShortest a->b {1,6} | 0.362 | 1 |
| paths(): ACYCLIC ShortestK(3) a->b {1,6} | 1.922 | 3 |
| paths(): ACYCLIC AllShortest a->b {1,6} | 1.105 | 3 |
| paths(): ACYCLIC ANY CHEAPEST a->b {1,6} | 8.607 | 1 |

Optimizations made during this phase (same benchmark, before → after):

| operation | before | after | change |
|--|--|--|--|
| Dijkstra a->b (weighted) | 15.9 ms | 0.17 ms | bidirectional Dijkstra over the cached transpose |
| k shortest walks, k=10 (hops / weighted) | 267 / 536 ms | 10.9 / 24 ms | A* label setting with exact reverse distances (`dist_to`) |
| Yen k=10 (hops / weighted) | 540 / 1,238 ms | 11.0 / 25 ms | same heuristic for every spur search (bans only remove edges, so it stays consistent) |
| k shortest walks / Yen, k=1 | 9.0 / 5.2 ms | 0.04 / 0.03 ms | k=1 goes to bidirectional search |
| ALL CHEAPEST WALK `{1,4}` with a zero-cost self-loop | `LimitExceeded` | correct (31 rows on `tests/corpus` wgraph) | bug fix: no same-length predecessors when `max` is finite |

The remaining cost of k shortest at k=10 is the one full reverse search for the heuristic: about 10 ms by hops, about 20 ms weighted.

### Selectors, modes and cheapest paths through the extension

`graph_table_json(..., 'cte' | 'csr')` with `COLUMNS (b.id, path_length(p), path_cost(p))`. "agree" compares the
row count, minimum cost and summed length per start between the engines. "n/a" means the CTE engine rejects the query
by design, because unbounded WALK path selectors need the CSR engine.

| query | cte cold / warm (ms) | csr cold / warm (ms) | warm speedup | rows per start | agree | peak RSS cte / csr (MB) |
|--|--|--|--|--|--|--|
| `ANY SHORTEST a->b {1,6}` | 1,194.5 / 1,183.91 | 219.5 / 0.25 | 4,716x | 1/1/1/1/1 | yes | 100 / 266 |
| `ALL SHORTEST a->b {1,6}` | 1,357.1 / 1,224.22 | 224.9 / 1.23 | 995x | 3/1/4/3/1 | yes | 100 / 281 |
| `ALL SHORTEST a->b +` | n/a (CSR only) | 224.6 / 1.35 | – | 3/1/4/3/1 | – | 22 / 279 |
| `SHORTEST 3 a->b {1,6}` | 1,217.2 / 1,210.29 | 229.5 / 8.61 | 141x | 3/3/3/3/3 | yes | 99 / 422 |
| `SHORTEST 2 GROUPS a->b {1,6}` | 1,198.9 / 1,197.06 | 227.7 / 9.02 | 133x | 31/10/4/8/8 | yes | 100 / 384 |
| `ANY CHEAPEST a->b {1,6}` | 1,113.6 / 1,103.14 | 213.0 / 6.19 | 178x | 1/1/1/1/1 | yes | 101 / 338 |
| `ANY CHEAPEST a->b +` | n/a (CSR only) | 213.5 / 0.25 | – | 1/1/1/1/1 | – | 22 / 278 |
| `ALL CHEAPEST a->b {1,6}` | 1,085.7 / 1,085.58 | 262.7 / 55.46 | 20x | 1/2/1/1/1 | yes | 100 / 484 |
| `CHEAPEST 3 a->b +` | n/a (CSR only) | 229.9 / 21.76 | – | 3/3/3/3/3 | – | 22 / 282 |
| `ANY SHORTEST TRAIL a->b {1,6}` | 1,380.1 / 1,375.36 | 205.6 / 0.24 | 5,685x | 1/1/1/1/1 | yes | 100 / 266 |
| `ALL SHORTEST ACYCLIC a->b {1,6}` | 1,371.0 / 1,378.40 | 203.8 / 1.11 | 1,237x | 3/1/4/3/1 | yes | 100 / 282 |
| `ALL ACYCLIC a->b {1,5}` | 135.9 / 127.30 | 206.9 / 0.52 | 246x | 3/1/0/3/1 | yes | 74 / 274 |
| `ALL TRAIL from a {1,3}` | 4.2 / 3.60 | 201.1 / 0.98 | 3.7x | 1327/1509/1161/969/578 | yes | 27 / 274 |
| `ALL SIMPLE from a {1,4}` | 27.5 / 25.45 | 209.8 / 8.42 | 3.0x | 13409/15201/11522/9816/5754 | yes | 39 / 272 |
| `ALL SHORTEST from a {1,3}` | 4.9 / 4.19 | 203.5 / 1.00 | 4.2x | 1310/1485/1159/965/578 | yes | 27 / 268 |

- Pinned-target selectors are 100–5,000x faster on CSR. Unbounded WALK selectors (`+`) work only on CSR and take
  0.25–22 ms.
- `ALL CHEAPEST {1,6}` (55 ms) is the slowest CSR selector. It runs a label search over (vertex, length) states up to
  length 6 without a target heuristic, then enumerates tight predecessor chains.
- Source-only enumerations with thousands of rows (`ALL TRAIL/SIMPLE/SHORTEST from a`) are only 3–4x faster. Like plain
  reachability, they are bound by per-row output (the `person` join and JSON), not by the search.
- Cold csr is about 200 ms, almost all of it loading and building the 1M-edge CSR. Every query after that reuses it.

### Plan cache and CSR cache (csr engine, one connection)

| query | cold: plan + CSR build (ms) | plan miss, CSR hit (ms) | plan hit, CSR hit (ms) | after `pgq_cache_clear()` (ms) | `pgq_to_sql` alone (ms) |
|--|--|--|--|--|--|
| reach `{1,4}` (json) | 170.9 | 2.870 | 2.787 | 163.6 | 0.084 |
| 1-hop join | 0.1 | 0.061 | 0.014 | < 0.1 | 0.060 |
| `ANY CHEAPEST a->b +` | 206.4 | 0.482 | 0.241 | 199.7 | 0.073 |

Plans are keyed by query text, so a different start literal is a plan miss but still a CSR hit. Planning
(parse, bind, generate SQL) costs 0.06–0.08 ms. A plan hit removes that cost, which matters for short queries: the 1-hop
join goes from 0.061 to 0.014 ms (4x). The CSR cache matters far more, saving about 165–200 ms per query on this
graph. `pgq_cache_clear()` drops both caches, so the next query pays the full cold cost again.

### Streaming (time to first row)

Warm caches. "first row" is `execute()` plus one `fetchone()` on `graph_table_json`.

| query | engine | all rows (ms) | LIMIT 10 (ms) | first row (ms) |
|--|--|--|--|--|
| reach `{1,6}` (~99k rows) | cte | 392.75 | 350.65 | 349.84 |
| reach `{1,6}` | csr | 49.86 | 4.19 | 3.22 |
| fixed 3-hop join | cte | 0.50 | 0.03 | 0.03 |
| fixed 3-hop join | csr | 0.49 | 0.03 | 0.03 |
| `ALL SIMPLE {1,4}` (~11.5k rows) | cte | 23.43 | 16.55 | 16.58 |
| `ALL SIMPLE {1,4}` | csr | 7.24 | 0.78 | 0.68 |

Streaming works: `LIMIT 10` stops early. On CSR the first row arrives after the single-source search (3.2 ms for
6-hop reach, 12x faster than draining all rows). On CTE it arrives only after the recursion and `GROUP BY` finish,
so `LIMIT` saves about 10%. Fixed patterns stream on both engines (0.03 ms to the first row).

### Reachability JSON gap at 4 hops: re-check

The `ext_bench.py --reps 5` rerun on the phase 2 build (warm medians in ms, json mode = count + `max(value ->> '$.len')`):

| hops | cte json | csr json | speedup json | cte sql | csr sql | speedup sql |
|--|--|--|--|--|--|--|
| 3 | 1.48 | 0.51 | 2.9x | 1.18 | 0.23 | 5.1x |
| 4 | 13.61 | 4.48 | 3.0x | 11.24 | 2.05 | 5.5x |
| 5 | 106.09 | 26.41 | 4.0x | 92.16 | 12.81 | 7.2x |
| 6 | 427.26 | 46.90 | 9.1x | 397.58 | 23.20 | 17x |

ANY SHORTEST: `{1,4}` 10.25 vs 0.08 ms (128x), `{1,6}` 1,282 vs 0.21 ms (6,100x), and `->+` times out on cte (> 30 s) vs 0.21 ms on csr.

The json gap at 4 hops is still 3.0x, below the 5x target. Profile of one start (11.5k result rows, warm):

| step | ms |
|--|--|
| `pgq_bfs` alone (`count(*)`) | 0.34 |
| + join `person b ON b.rowid = d` | 1.93 |
| + `graph_table_json` (count only) | 2.75 |
| + `value ->> '$.len'` per row (benchmark's own parse) | 5.06 |

The search accounts for 7% of the time. The per-row join back to `person` (11.5k random rowid seeks, about 1.6 ms)
is the single largest cost. JSON building and parsing add about 3 ms, and the CTE pays that too, which caps the ratio.
Known opportunity (agreed with core and recorded in `docs/history/phase2-core.md` §6, to be scheduled after the DDD refactor): when the destination vertex is only referenced by its key column (`b.id`), run
`pgq_bfs` in key space, with edge SQL `... WHERE src IN (SELECT id FROM person) AND dst IN (SELECT id FROM person)`
evaluated once at CSR build time and then cached. Then `d AS id` is output with no join. The estimate is about
0.35 ms + JSON, about 8–10x end to end. The conditions agreed with core: the destination is used only by its key, there is no element
`WHERE` and no discriminator mask, it is a single vertex table, and it has a single-column PK/UNIQUE key. Until that lands, the 5x target is met at 4 hops in sql mode (5.5x) and at
6 hops in json mode (9.1x), but not in json mode at 4 hops.

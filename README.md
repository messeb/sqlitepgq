# SQLitePGQ

A loadable SQLite extension, written in Rust, that brings SQL/PGQ (ISO/IEC 9075-16) property-graph queries to SQLite. The `CREATE PROPERTY GRAPH` and `MATCH ... COLUMNS (...)` syntax follows [DuckPGQ](https://duckpgq.org/documentation/sql_pgq/). A graph is a view over existing tables, so no data is copied. Fixed patterns compile to plain SQL joins. Quantified paths (`{n,m}`, `*`, `+`) with SQL/PGQ path selectors (`ANY SHORTEST`, `ALL SHORTEST`, `SHORTEST k [GROUPS]`, `ANY [k]`, `ALL`), path modes (`WALK`, `TRAIL`, `ACYCLIC`, `SIMPLE`) and weighted paths (`ANY CHEAPEST`, `ALL CHEAPEST`, `CHEAPEST k`, `path_cost(p)`) compile either to `WITH RECURSIVE` or to native CSR searches (crate `pgq-csr`).

See [FEATURES.md](FEATURES.md) for the supported and unsupported feature matrix.

## Build

```sh
cargo build --release        # -> target/release/libsqlitepgq.dylib (.so on Linux, .dll on Windows)
cargo test                   # unit tests + golden end-to-end tests
```

The golden tests in `crates/sqlitepgq/tests/golden.rs` load the built extension into a `sqlite3` CLI. On macOS, `/usr/bin/sqlite3` cannot load extensions. The tests use Homebrew's `/opt/homebrew/opt/sqlite/bin/sqlite3`, or `$SQLITE3_BIN` if set, and skip with a message if neither is available. Python's `sqlite3` module works too, if it was built with extension loading (`conn.enable_load_extension(True)`).

## Quick start

```sql
.load ./target/release/libsqlitepgq

CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE knows  (src INTEGER, dst INTEGER, since INTEGER);

SELECT pgq_create_graph('
  CREATE PROPERTY GRAPH social
    VERTEX TABLES (person LABEL Person)
    EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                       DESTINATION KEY (dst) REFERENCES person (id)
                       LABEL Knows)');

-- A: table-valued function, one JSON object per row
SELECT value ->> '$.name' AS friend
FROM graph_table_json('social',
  'MATCH (a:Person WHERE a.name = ''Alice'')-[k:Knows]->{1,3}(b:Person)
   COLUMNS (b.name AS name)');

-- B: virtual table with real columns; constraints are pushed into the generated SQL
CREATE VIRTUAL TABLE temp.friends USING graph_table(
  graph = social,
  query = 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b)');
SELECT * FROM friends WHERE a = 'Alice';

-- Shortest paths
SELECT value FROM graph_table_json('social',
  'MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person)
   COLUMNS (b.name, path_length(p) AS hops, vertices(p) AS via)');

-- Path selectors and modes: <selector> [<mode>] [PATH | PATHS]
SELECT value FROM graph_table_json('social',
  'MATCH p = ALL SHORTEST TRAIL (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person WHERE b.id = 4)
   COLUMNS (vertices(p) AS via, edges(p) AS e)');

-- Weighted paths: a COST column in the DDL (EDGE TABLES (knows ... LABEL Knows COST since)),
-- or a per-query COST expression on the edge pattern
SELECT value FROM graph_table_json('social',
  'MATCH p = ANY CHEAPEST (a:Person WHERE a.id = 1)-[k:Knows COST k.since - 2000]->+(b:Person)
   COLUMNS (b.name, path_cost(p) AS cost, path_length(p) AS hops)');

-- Inspect
SELECT pgq_to_sql('social', 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.id, b.id)');
SELECT * FROM pgq_graphs;
SELECT pgq_drop_graph('social');
```

Graph definitions persist in catalog tables (`_pgq_graph`, `_pgq_vertex`, `_pgq_edge`, `_pgq_label`, `_pgq_meta`) in the same database file, so they survive reconnects. The query string may also be written in the full form, `FROM GRAPH_TABLE (social MATCH ... COLUMNS (...))`. In that case the graph argument of `graph_table_json` can be `NULL`.

## SQL reference

| Object | Kind | Description |
|--|--|--|
| `pgq_version()` | scalar | Extension version |
| `pgq_create_graph(ddl)` | scalar | Runs `CREATE [OR REPLACE] PROPERTY GRAPH [IF NOT EXISTS] ...` (also accepts `DROP PROPERTY GRAPH`). Validates tables, key columns and labels. |
| `pgq_drop_graph(name [, if_exists])` | scalar | Removes a graph from the catalog. Base tables are untouched. |
| `pgq_graphs` | table | `name, vertex_tables, edge_tables, labels, ddl, created_at` |
| `pgq_describe_graph(name)` | scalar | Resolved catalog entry as JSON (tables, keys, properties, labels) |
| `pgq_to_sql(graph, query [, engine])` | scalar | The SQL generated for a query |
| `graph_table_json(graph, query [, engine])` | table-valued | Column `value`: one JSON object per result row, keyed by column name |
| `graph_table` | vtab module | `CREATE VIRTUAL TABLE t USING graph_table(graph = g, query = '...' [, engine = csr])`. Columns come from `COLUMNS (...)`. |
| `pgq_engine([auto\|cte\|csr])` | scalar | Get or set the engine used for quantified edges on this connection. Each connection starts with env `SQLITEPGQ_ENGINE` (default `auto`). |
| `pgq_config(key [, value])` | scalar | Per-connection settings: `engine`, and `max_paths` (default 1,000,000), the per-source cap on enumerated paths for path selectors and modes. Exceeding it is an error rather than a silent truncation. |
| `pgq_cache_stats()` | scalar | JSON `{plans, hits, misses, csr_graphs, csr_edges, engine, max_paths}` for this connection |
| `pgq_cache_clear()` | scalar | Drops this connection's cached plans and CSR graphs |
| `pgq_bfs(edge_sql, source, min_len, max_len, want_paths, id_div)` | table-valued | Native shortest-walk BFS over `edge_sql` (`SELECT src, dst [, edge_id] ...`), with `max_len = -1` meaning unbounded. Columns: `d, len, vertices, edges`. A `d = ?` constraint (or `IN`) is pushed down as an early-exit single-target search. Used by the CSR plans and callable directly. |
| `pgq_paths(edge_sql, source, min_len, max_len, mode, selector, k, want_paths, id_div, edge_div)` | table-valued | Native path search for selectors, modes and cheapest paths. `edge_sql` returns `src, dst, edge_id [, cost]`. `mode` is `walk`, `trail`, `acyclic` or `simple`. `selector` is `all`, `any`, `any_k`, `any_shortest`, `all_shortest`, `shortest_k`, `shortest_k_groups`, `any_cheapest`, `all_cheapest` or `cheapest_k`. Columns: `d, len, cost, vertices, edges`. `d = ?` is pushed down. |

## Engines for quantified edges

- `cte`: `WITH RECURSIVE`. If no path list is needed, it deduplicates on `(source, node, length)`. Bounded searches are polynomial. Unbounded searches are capped at `min + |nodes|` steps, which is correct but slow on large graphs. If `vertices(p)`/`edges(p)` are used, it carries a JSON path with a cycle guard. That is exponential on dense graphs and fine on small ones.
- `csr`: `pgq_bfs` builds a CSR adjacency (crate `pgq-csr`) from the edge tables and runs a product-state BFS (walk semantics with a minimum length). The CSR is cached per connection and edge query, and rebuilt automatically when `total_changes()`, `PRAGMA data_version` or `schema_version` change.
- `auto` (default): for plain quantifiers, `cte` when the upper bound is at most 3 and `csr` otherwise (unbounded `*`/`+`, larger bounds). Anything with a selector other than `ANY [SHORTEST]`, a non-`WALK` mode, or a cost always uses `csr`.
- Path selectors, modes and costs under `cte`: the recursion enumerates paths and carries JSON vertex and edge lists, with the mode as a recursion guard (TRAIL: no repeated edge id; ACYCLIC: no repeated vertex; SIMPLE: no repeated vertex except a closing return to the start). A window function (`row_number`, `rank`, `dense_rank`) over `(source, destination)` then applies the selector. That needs a finite search space, so an unbounded `WALK` with `ALL`, `ALL SHORTEST`, `SHORTEST k`, `ANY k` or a `CHEAPEST` selector is an error under `cte`. Use `csr` or `auto`, bound the quantifier, or pick a non-`WALK` mode.

Plans are cached per connection, keyed by (graph, query, engine), and validated against `schema_version` and a catalog revision counter. CSR graphs are cached per connection and edge query. Plans and CSR graphs built inside an open transaction are not cached, so a `ROLLBACK` cannot leave stale entries behind. The engine setting and both caches are per connection, and are freed when the connection closes. `graph_table_json` and `graph_table` stream: each `xNext` steps the generated statement, so `LIMIT` stops early. A single-source CSR search still runs to completion before its first row, and under `cte` a quantified edge's recursion and its `GROUP BY` or window are computed before the first row.

Rough numbers (2,000 vertices, 10,000 random edges, `ANY SHORTEST ...->+` from one vertex): CSR about 1 ms, CTE about 31 s. With 20,000 vertices and 100,000 edges, CSR takes about 10 ms. See `bench/` for the full benchmark.

## Semantics

- Walk semantics (the DuckPGQ default). A quantified edge without a selector or mode returns one row per distinct (source, destination) pair. Its `path_length` is the shortest qualifying walk. `{0,m}`, `{,m}` and `*` include the source itself at length 0.
- Selectors apply per (source, destination) pair of the quantified edge. `ANY`, `ANY SHORTEST` and `ANY CHEAPEST` give one row per pair. `ALL SHORTEST`, `SHORTEST k`, `SHORTEST k GROUPS`, `ANY k`, `ALL CHEAPEST`, `CHEAPEST k` and `ALL` give one row per path. A non-`WALK` mode without a selector returns all paths of that mode, as a bag. Ties among equal paths are broken arbitrarily. `CHEAPEST` orders by the sum of edge costs, then by length.
- A pattern with a selector or a non-`WALK` mode may contain at most one quantified edge. The mode applies within that edge's path, and also among the pattern's fixed edges and its named vertices (pairwise distinct). It does not apply between interior vertices of the quantified path and the other fixed elements. Selectors other than `ALL`, `ALL SHORTEST` and `SHORTEST k GROUPS` need a quantified edge (write `{1,1}` for a single hop).
- Costs come from the edge pattern's `COST expr`, or else from the edge table's DDL `COST column`. They must be numeric, finite and `>= 0`, otherwise the query fails. `path_cost(p)` sums the costs along `p`. Without any cost source, it is an error. An undirected step traverses a self-loop once.
- `vertices(p)` and `edges(p)` return JSON arrays of SQLite rowids. SQLite rowids are 1-based, where DuckDB's are 0-based. `element_id(v)` returns `{"label":..,"rowid":..}`.
- Vertex tables need a primary key or a declared reference. `WITHOUT ROWID` tables are not supported as graph elements.

## Layout

```
crates/pgq-parser    SQL/PGQ lexer + parser (hand-written), errors with line/column
crates/pgq-catalog   property-graph domain model (DDD refactor, see docs/ddd/)
crates/pgq-planner   binder, SQL generation (joins, UNION ALL label combos, recursive CTE, pgq_bfs / pgq_paths calls)
crates/pgq-csr       CSR adjacency, BFS / shortest walks, path selectors x modes, Dijkstra / Yen (pure Rust)
crates/sqlitepgq     cdylib: entry point sqlite3_sqlitepgq_init, functions, virtual tables (streaming),
                     per-connection state (conn.rs: engine, plan cache, CSR cache), catalog facade
crates/arch-tests    architecture rules (layering, catalog-table access)
tests/               differential corpus vs DuckDB + DuckPGQ (tests/.venv/bin/python tests/difftest.py -v)
bench/               datasets and benchmarks
```

All SQLite callbacks (scalar functions, virtual-table methods, and the entry point) run under `catch_unwind`. A panic becomes an SQL error instead of aborting the host process.

## Tests

- `cargo test`: parser, planner and CSR unit and property tests, plus 61 golden end-to-end tests. Quantifier and path-selector cases run under both `cte` and `csr`.
- `tests/.venv/bin/python tests/difftest.py -v`: a differential corpus with 73 cases compared against DuckDB + DuckPGQ or documented results, plus 35 path-selector, mode and weighted cases checked against a brute-force path oracle (`tests/pathoracle.py`). It runs under the default engine, `cte` and `csr`. The report goes to `tests/REPORT.md`. `tests/robustness2.py` covers the plan cache, streaming and per-connection engines.

## License

MIT

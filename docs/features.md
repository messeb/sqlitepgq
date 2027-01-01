# SQLitePGQ feature matrix

Status: **yes** = implemented and tested. **partial** = works, with the limits noted. **no** = rejected with an error message. The reference is the DuckPGQ documentation ([SQL/PGQ](https://duckpgq.org/documentation/sql_pgq/), [property graph](https://duckpgq.org/documentation/property_graph/), [pattern matching](https://duckpgq.org/documentation/pattern_matching/), [path finding](https://duckpgq.org/documentation/path_finding/)).

## DDL

| Feature | Status | Notes |
|--|--|--|
| `CREATE PROPERTY GRAPH g VERTEX TABLES (...) EDGE TABLES (...)` | yes | via `pgq_create_graph(ddl)` |
| `CREATE OR REPLACE`, `IF NOT EXISTS` | yes | |
| `DROP PROPERTY GRAPH [IF EXISTS]` | yes | `pgq_create_graph('DROP ...')` or `pgq_drop_graph(name)` |
| `LABEL l`, table name as default label | yes | Labels must be unique within a graph |
| `table AS alias` | yes | |
| `PROPERTIES (c, c AS p)`, `PROPERTIES ARE ALL COLUMNS [EXCEPT (...)]`, `NO PROPERTIES` | yes | |
| `SOURCE KEY (c) REFERENCES v (k) DESTINATION KEY ...` | yes | Composite keys supported |
| `SOURCE v DESTINATION w` shorthand (key inferred from a declared FK or PK) | yes | Errors on ambiguity, like DuckPGQ |
| `LABEL l IN col (a, b, ...)` (discriminator labels) | yes | `col` is an integer bitmask (bit i = i-th label), as in DuckPGQ |
| Validation (tables, columns, keys exist; edge endpoints are vertex tables) | yes | |
| `COST col` on an edge table | yes | Default edge cost for `CHEAPEST` and `path_cost`; `col` must exist |
| Persisted catalog in the database file | yes | `_pgq_*` tables in `main` |
| Graphs over tables in attached databases | partial | Tables may be schema-qualified; the catalog always lives in `main` |
| `WITHOUT ROWID` tables as graph elements | no | |
| `ALTER PROPERTY GRAPH` | no | Use `CREATE OR REPLACE` |

## Pattern matching

| Feature | Status | Notes |
|--|--|--|
| `MATCH ... COLUMNS (...)`, bare or wrapped in `FROM GRAPH_TABLE (g ...)` | yes | |
| Vertex patterns `(v:Label WHERE ...)`, `(:L)`, `()` | yes | Unlabeled vertices are inferred from edge endpoints, or expand to all vertex tables |
| Label disjunction `:A\|B`, `IS A` | yes | UNION ALL over table combinations; missing properties are NULL |
| Edges `->`, `<-`, `-` (any direction), `<->` (both directions) | yes | Abbreviated `->`, `<-`, `-` without brackets too |
| Element `WHERE` on vertices and edges | yes | |
| Pattern-level `WHERE` | yes | |
| Multiple comma-separated path patterns, shared variables | yes | |
| Optional edge `-[e]->?(v)` | yes | LEFT JOIN |
| `COLUMNS (expr AS alias, v.prop, *)` with arbitrary SQLite expressions | yes | |
| Omitted `COLUMNS` | yes | All properties of named vertices |
| `element_id(v)`, whole element `v` as a column | yes | JSON object |
| Subqueries inside `WHERE`/`COLUMNS` referencing pattern variables | partial | Plain SQL subqueries work; pattern variables inside them are not rewritten |
| `MATCH` inside SQL without a string wrapper | no | Would need a fork of SQLite's parser |

## Quantifiers and paths

| Feature | Status | Notes |
|--|--|--|
| `{n}`, `{n,m}`, `{,m}`, `{n,}`, `*`, `+` on a single edge | yes | Walk semantics; one row per (source, destination) pair with the shortest length |
| Quantified undirected edges `-[]-{n,m}` | yes | |
| Quantified edge with element `WHERE` | yes | Applies to every hop |
| Quantified edges across several vertex tables | yes | Node ids encoded as `rowid * K + table_index` |
| `ANY SHORTEST`, `ANY` | yes | One row per (source, destination) |
| `ALL SHORTEST`, `SHORTEST k`, `SHORTEST k GROUPS`, `ANY k`, `ALL` | yes | One row per path. Unbounded `WALK` needs `csr` (or `auto`). |
| Path modes `WALK`, `TRAIL`, `ACYCLIC`, `SIMPLE` (+ optional `PATH`/`PATHS`) | yes | Mode applies to the quantified edge's path, and to the fixed elements and named vertices of the pattern |
| `ANY CHEAPEST`, `ALL CHEAPEST`, `CHEAPEST k`, `path_cost(p)` | yes | Costs from `-[e COST expr]->` or the DDL `COST` column; must be numeric, finite, >= 0 |
| Path enumeration cap | yes | `pgq_config('max_paths', n)` per connection; exceeding it is an error, not a truncation |
| Path variable `p = ...`, `path_length(p)`, `vertices(p)`, `edges(p)`, `element_id(p)` | yes | JSON arrays of rowids |
| Several quantified edges in one pattern with a selector or mode | no | At most one; plain quantifiers may still be combined |
| Selectors that pick a subset (`ANY`, `SHORTEST k`, `CHEAPEST`...) on patterns without a quantified edge | no | Use `-[e]->{1,1}` |
| `<->` quantified | no | |
| Quantified parenthesized subpaths `((a)-[]->(b)){2}` | no | |

## Execution

| Feature | Status | Notes |
|--|--|--|
| Fixed patterns as join SQL (uses SQLite's planner and indexes) | yes | |
| `WITH RECURSIVE` engine (`cte`) | yes | Polynomial when no path list is needed; exponential with `vertices`/`edges` on dense graphs |
| Native CSR BFS engine (`csr`, `pgq_bfs`) | yes | Cached per connection and edge query; invalidated by data or schema changes, including attached databases |
| Key-space CSR plan (destination used only by its rowid key) | yes | Skips the join back to the vertex table; same results as the join, including after DML that leaves dangling edge keys |
| Native path selectors / modes / Dijkstra (`csr`, `pgq_paths`) | yes | Used for all selectors, modes and costs under `auto` |
| Engine choice `auto`/`cte`/`csr` | yes | Per connection: `pgq_engine()` or `pgq_config('engine', ..)`, seeded from `SQLITEPGQ_ENGINE`; per query via the third argument / `engine =` |
| `graph_table` vtab constraint pushdown (`=`, `<`, `<=`, `>`, `>=`, `<>`, `IS`, `LIKE`, `GLOB`) | yes | Only for comparisons with the `BINARY` collation; SQLite evaluates the others itself |
| Panic safety (`catch_unwind` on all callbacks) | yes | |
| Plan cache | yes | Per connection, up to 256 plans, oldest dropped first, key (graph, query, engine), validated by `schema_version` plus the catalog revision; `pgq_cache_stats()`, `pgq_cache_clear()` |
| Streaming results | yes | `graph_table_json` / `graph_table` step the generated statement in `xNext`, so `LIMIT` stops early. A single-source CSR search, or a CTE recursion plus its aggregation, completes before its first row. |
| Transaction safety of caches | yes | Plans and CSR graphs built inside an open transaction are not cached |
| Writes through the graph | no | Write to the base tables |
| Graph algorithms (PageRank, WCC, ...) | no | |

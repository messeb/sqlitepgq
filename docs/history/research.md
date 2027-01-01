# SQLite Graph Extension – Research (2026-12-31)

Goal: a DuckPGQ-like graph layer (SQL/PGQ, `GRAPH_TABLE ... MATCH`) for SQLite.

## 1. How SQLite extensions work

Source: https://www.sqlite.org/loadext.html, https://www.sqlite.org/vtab.html

- An extension is a shared library (`.dylib`/`.so`/`.dll`) with an entry point `sqlite3_<name>_init(db, pzErrMsg, pApi)`. You load it with `.load ./ext` in the CLI, `load_extension()` in SQL, or `conn.load_extension()` in Python and rusqlite. You can also link it statically and register it with `sqlite3_auto_extension`.
- What an extension can register:
  - Scalar functions (`sqlite3_create_function_v2`)
  - Aggregate and window functions
  - Collations
  - Virtual tables (`sqlite3_create_module_v2`). A virtual table has `xBestIndex`, `xFilter`, `xNext`, `xColumn`, and optionally `xUpdate`. This lets you plug your own query planning and storage into SQLite.
  - Table-valued functions, also called eponymous virtual tables: `SELECT * FROM my_fn('arg')`
  - A VFS, the storage and I/O layer
  - Hooks: commit, update, authorizer, preupdate
- Hard limit: SQLite has no parser extension API. DuckDB does have one, and that is how DuckPGQ adds `CREATE PROPERTY GRAPH` and `GRAPH_TABLE`. On SQLite you must take one of these routes:
  1. Embed the query language in a string, e.g. `SELECT * FROM pgq('MATCH (a)-[e]->(b) ...')` or `SELECT cypher('...')`. GraphQLite does this.
  2. Translate the query to SQL in front of SQLite, in your own wrapper or driver.
  3. Fork SQLite's `parse.y` (Lemon grammar). This gives native syntax, but you must keep the fork in sync with upstream.

### Language options
| Language | Toolkit | Notes |
|--|--|--|
| C | `sqlite3ext.h` | Reference; see `ext/misc/*.c` in the SQLite source (e.g. `closure.c`, `series.c`) |
| Rust | [sqlite-loadable-rs](https://github.com/asg017/sqlite-loadable-rs) | Scalar functions, table functions, virtual tables (writable is experimental) |
| Rust | [sqlite3_ext](https://docs.rs/crate/sqlite3_ext) | Most complete virtual table coverage |
| Rust | [rusqlite](https://crates.io/crates/rusqlite) `loadable_extension` + `vtab` | Virtual tables are read-only |

## 2. Native graph support in SQLite

- Recursive CTEs (`WITH RECURSIVE`) already let you traverse a graph: reachability, hop limits, paths as strings ([SQLite docs](https://www.sqlite.org/lang_with.html)). This is the natural compile target for a PGQ translator.
- `ext/misc/closure.c` is a transitive-closure virtual table that ships in the SQLite source. It is a small, good template for a traversal virtual table.
- SQLite has no SQL/PGQ support and has not announced plans for it ([jamsql overview](https://jamsql.com/blog/2026-07-11-sql-pgq-graph-table-oracle-postgresql/), [SQLite forum](https://sqlite.org/forum/forumpost/41c9e4bf5625063f?raw)).

## 3. Existing graph extensions and libraries for SQLite

| Project | Type | Language | Query | Status | Use as a base? |
|--|--|--|--|--|--|
| [GraphQLite](https://github.com/colliery-io/graphqlite) (colliery-io) | Loadable extension, MIT | C core; Rust and Python bindings | openCypher via `cypher()`, 15+ algorithms (PageRank, Louvain, Dijkstra, BFS, WCC...) | v1.1.0, active (Dec 2026) | Best base. It has a complete parser, translator and executor pipeline. Drawbacks: EAV property storage, "7 or more inserts" per node, and correlated subqueries are slow on large results ([humemdb analysis](https://github.com/humemai/humemdb/blob/main/docs/research/graph-first-use.md)) |
| [sqlite-graph](https://github.com/agentflare-ai/sqlite-graph) (agentflare) | Loadable extension | C | Cypher subset + virtual tables | Alpha v0.1.0, quiet since Nov 2025 | Useful for learning its virtual table design, not as a foundation |
| simple-graph | Schema + SQL templates | SQL (+bindings) | Recursive CTEs over JSON nodes and edges | Inactive since Feb 2025 | Reference for the storage schema |
| [graphdblite](https://pypi.org/project/graphdblite/) | Library on top of SQLite | Python | Cypher, shortestPath | 0.3.x | Not an extension |
| [LeanGraph](https://www.npmjs.com/package/leangraph-extended) | Library on top of better-sqlite3 | TS | Cypher + APOC | 2.0 | Not an extension |

None of these implements SQL/PGQ. They all speak Cypher.

## 4. DuckPGQ: what to copy

- `CREATE PROPERTY GRAPH g VERTEX TABLES (...) EDGE TABLES (... SOURCE KEY ... REFERENCES ... DESTINATION KEY ...)` maps the graph onto existing tables. No data is copied. This is the opposite of GraphQLite's own-tables approach.
- `FROM GRAPH_TABLE (g MATCH (a:Person)-[k:Knows]->{1,3}(b) WHERE ... COLUMNS (...))`
- Fixed-length patterns are rewritten into ordinary joins. Variable-length patterns and shortest paths build a CSR (compressed sparse row) adjacency structure on the fly and then run a multi-source BFS in a UDF.

## 5. Recommended architecture: "SQLitePGQ"

```
SQL:  SELECT * FROM graph_table('g', 'MATCH (a:Person)-[:Knows]->{1,3}(b) COLUMNS (a.name, b.name)');
        |
  [1] Catalog: CREATE PROPERTY GRAPH stored as rows in _pgq_graph/_pgq_vertex/_pgq_edge
      (set via SELECT pgq_create_graph('...DDL...'))
  [2] Parser (Rust: pest/chumsky, or reuse GraphQLite's C parser)
  [3] Planner:
       - fixed-length patterns  -> plain JOIN SQL          (SQLite planner + indexes do the work)
       - quantifiers {n,m}/*    -> WITH RECURSIVE + cycle guard
       - ANY SHORTEST / heavy   -> native operator: CSR cache + BFS/Dijkstra table function
  [4] Execution: graph_table virtual table prepares the generated SQL via sqlite3_prepare_v2
      and returns its rows; columns are declared dynamically from COLUMNS(...)
  [5] CSR cache invalidated through update/commit hooks or a data_version check
```

Key design points:
- Dynamic result columns: a table-valued function needs a fixed schema. Use `CREATE VIRTUAL TABLE q USING pgq(graph=g, query='...')` with `sqlite3_declare_vtab` set from `COLUMNS`, or return JSON rows and unpack them with `json_each`.
- Also expose a `pgq_to_sql('...')` function that returns the generated SQL. It helps a lot with debugging and testing.
- Language: Rust with `sqlite-loadable-rs` or `sqlite3_ext` (memory-safe parser, easy CSR and BFS with `petgraph`), or fork GraphQLite in C and swap its Cypher front end for a PGQ one.

## 6. Roadmap
1. Spike: a recursive-CTE reachability benchmark on 1M edges, to get a baseline.
2. A minimal Rust extension with `pgq_create_graph` and `pgq_to_sql`, supporting fixed-length MATCH only.
3. A `graph_table` virtual table with dynamic columns.
4. Quantifiers through recursive CTEs, then a CSR plus BFS native path, with a benchmark against step 1.
5. Shortest path and path modes (WALK/TRAIL/ACYCLIC), and optionally a Cypher front end that shares the same planner.

## Open risks
- There is no native syntax. A query is always a function call around a string, unless you fork SQLite.
- Performance of recursive CTEs grows quickly beyond 3–4 hops, which is why the CSR path is needed.
- `sqlite-loadable-rs` is still at 0.0.x, so its API is unstable.

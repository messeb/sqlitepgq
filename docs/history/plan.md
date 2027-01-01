# PLAN – SQLitePGQ: SQL/PGQ graph queries for SQLite

Based on [research.md](research.md). Goal: a loadable SQLite extension, written in Rust, that brings DuckPGQ-style property-graph queries (SQL/PGQ, ISO/IEC 9075-16) to SQLite. The graph is defined over existing tables, so no data is copied.

## 1. Scope

### In scope (v1)
- Define a property graph over existing tables (vertex tables and edge tables with source and destination keys)
- `MATCH` with labels, property filters (`WHERE`), and `COLUMNS (...)`
- Fixed-length patterns, directed `->`, `<-` and undirected `-`
- Bounded quantifiers `{n,m}` and unbounded `*` / `+` (with a cycle guard)
- `ANY SHORTEST` paths, path length, and the vertex/edge list as JSON
- A debug function `pgq_to_sql()`

### Out of scope (v1)
- Native SQL syntax without a string wrapper (that would need a fork of SQLite's parser)
- Writes through the graph (insert, update and delete go to the base tables directly)
- GQL or Cypher as a second front end (possible later, sharing the same planner)
- Graph algorithms like PageRank and Louvain (later, as table-valued functions)

## 2. Target API

```sql
.load ./target/release/libsqlitepgq

-- Graph definition (DuckPGQ-compatible DDL as a string)
SELECT pgq_create_graph('
  CREATE PROPERTY GRAPH social
    VERTEX TABLES (person LABEL Person)
    EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                       DESTINATION KEY (dst) REFERENCES person (id)
                       LABEL Knows)');
SELECT pgq_drop_graph('social');
SELECT * FROM pgq_graphs;                         -- catalog view

-- Querying, variant A: table-valued function, JSON rows
SELECT j.value ->> '$.name' AS friend
FROM graph_table_json('social',
  'MATCH (a:Person WHERE a.name = ''Alice'')-[k:Knows]->{1,3}(b:Person)
   COLUMNS (b.name AS name)') AS j;

-- Querying, variant B: virtual table with real columns
CREATE VIRTUAL TABLE temp.friends USING graph_table(
  graph = social,
  query = 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b)');
SELECT * FROM friends WHERE a = 'Alice';

-- Debugging
SELECT pgq_to_sql('social', 'MATCH (a)-[:Knows]->(b) COLUMNS (a.id, b.id)');
```

## 3. Architecture

```
crates/
  pgq-parser/     # SQL/PGQ grammar -> AST (chumsky or pest), no SQLite dependency
  pgq-planner/    # AST + catalog -> logical plan -> SQL string / native operator
  pgq-csr/        # CSR adjacency, BFS / shortest path (pure Rust)
  sqlitepgq/      # cdylib: entry point, functions, virtual tables, catalog, hooks
tests/            # sqllogictest-style .test files + Rust integration tests
bench/            # datasets (LDBC SNB SF0.1/SF1), scripts, results
```

### Pipeline
1. **Catalog**: tables `_pgq_graph`, `_pgq_vertex`, `_pgq_edge` and `_pgq_label`, stored in the same database file. On creation the DDL is checked: the tables, key columns and foreign keys must exist.
2. **Parser**: the `MATCH`/`COLUMNS` string becomes an AST. Errors carry the position in the query.
3. **Binder**: resolves labels to tables and properties to columns, and checks types.
4. **Planner**:
   - Fixed patterns become a JOIN chain. This uses SQLite's own planner and indexes.
   - Quantifiers become `WITH RECURSIVE` with a depth counter and a visited path (JSON or string), so cycles terminate.
   - `ANY SHORTEST` / `*` beyond a depth threshold go to the native CSR operator (`pgq_bfs(...)` table-valued function).
5. **Execution**: the virtual table's `xFilter` prepares the generated SQL with `sqlite3_prepare_v2` and passes the rows through. A plan cache is keyed by (graph, query, schema_version).
6. **CSR cache**: built lazily for each edge table. It is invalidated through `PRAGMA data_version` and `schema_version`, or through an update hook.

## 4. Milestones

| # | Milestone | Content | Done when |
|--|--|--|--|
| M0 | Baseline | Generate test data (1M edges). Measure reachability with a hand-written recursive CTE for 1–6 hops | `bench/baseline.md` with numbers |
| M1 | Skeleton | Cargo workspace, `sqlite-loadable-rs`, a `pgq_version()` function, CI (macOS arm64, Linux x64) | `.load` works, CI is green |
| M2 | Catalog | `pgq_create_graph` / `pgq_drop_graph` / `pgq_graphs`, DDL parser, validation | DuckPGQ examples are accepted, errors are clear |
| M3 | Fixed MATCH | Parser, binder, JOIN planner, `pgq_to_sql`, `graph_table_json` | 30+ golden tests (query → SQL → result) |
| M4 | graph_table vtab | Dynamic columns via `sqlite3_declare_vtab`, `WHERE` pushdown through `xBestIndex` | Variant B from section 2 works |
| M5 | Quantifiers | `{n,m}`, `*`, `+`, cycle guard, path length | Matches the results of a reference implementation (DuckPGQ) on the test graph |
| M6 | CSR + BFS | `pgq-csr`, `ANY SHORTEST`, cache invalidation, automatic choice between CTE and CSR | At least 5× faster than M0 at ≥4 hops |
| M7 | Release 0.1 | Docs, examples, prebuilt binaries, Python wheel (optional) | Tag v0.1.0 |

## 5. Testing strategy
- **Differential tests**: run the same queries against DuckDB + DuckPGQ (the reference) and SQLitePGQ, and compare the result sets.
- **Golden tests**: snapshot the output of `pgq_to_sql` (insta).
- **Property-based tests** (proptest): random graphs, comparing BFS against a CTE result.
- **Fuzzing** the parser (cargo-fuzz). It must never panic across the FFI boundary: use `catch_unwind` in every callback.
- **Benchmark**: LDBC SNB Interactive queries IC2/IC9/IC13 (shortest path).

## 6. Technology decisions
| Topic | Choice | Reason / alternative |
|--|--|--|
| Language | Rust | Memory safety in the parser and CSR. Alternative: fork GraphQLite (C) and swap its front end |
| SQLite binding | `sqlite-loadable-rs` | Ergonomic. Fallback: `sqlite3_ext` (more complete virtual tables) |
| Parser | `chumsky` | Good error messages. Alternative: `pest` |
| Reference DB | DuckDB + duckpgq | Same standard, used for differential tests |
| License | MIT | Compatible with GraphQLite and DuckPGQ (can reuse their ideas and code) |

## 7. Risks and countermeasures
| Risk | Countermeasure |
|--|--|
| Recursive CTEs explode with dense graphs | Depth limit, the CSR path from M6, automatic switch based on estimated fan-out |
| Virtual table columns must be fixed when the table is created | Variant A (JSON) as the universal path, variant B for fixed queries |
| `sqlite-loadable-rs` is unstable (0.0.x) | Keep a thin adapter layer of our own, so switching to `sqlite3_ext` stays possible |
| Stale CSR cache | Check `data_version` before every query; optional update hook |
| A panic or UB across the FFI boundary | `catch_unwind`, fuzzing, Miri on the pure crates |
| The SQL/PGQ standard is large | Strict v1 scope; track features in `FEATURES.md` like DuckPGQ does |

## 8. Next concrete steps
1. Set up the Cargo workspace and the `pgq_version()` hello extension (M1).
2. Write the data generator and the CTE baseline benchmark (M0).
3. Collect the DuckPGQ grammar and examples as the test corpus (`tests/corpus/`).
4. Draft the catalog schema and `pgq_create_graph` (M2).

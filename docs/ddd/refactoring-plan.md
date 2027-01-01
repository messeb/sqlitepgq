# Refactoring plan

Every step keeps `cargo test --workspace` and `tests/run_all.sh` green and keeps the SQL surface, error texts and persisted catalog format unchanged. Ownership: files owned by a feature builder are only edited after the owner hands them over (see "Coordination").

## Module mapping

| Current | Target | Context / layer | Step |
|--|--|--|--|
| — | `crates/arch-tests/` (test-only crate) | enforcement | R1 |
| — | `crates/pgq-catalog/src/{names,ids,model,events,error,repository,schema,definition,memory}.rs` | Graph Catalog / domain | R1 |
| `pgq-planner/src/catalog.rs` (`Graph`, `VertexTable`, `EdgeTable`, `Property`, `Discriminator`) | `pgq-catalog/src/model.rs`; planner keeps `pub use pgq_catalog::*` | Graph Catalog | R2 |
| `pgq-planner/src/catalog.rs` (`qi`, `qs`, `qtable`) | `pgq-planner/src/sql.rs` (re-exported at crate root) | Query Planning | R2 |
| `sqlitepgq/src/catalog.rs` `resolve_graph`, `build_vertex`, `build_edge`, `resolve_endpoint`, `resolve_properties`, `find_col`, `find_vertex`, `check_edges_complete` (validation part) | `pgq-catalog/src/definition.rs` (`GraphDefinitionService`) | Graph Catalog / domain service | R3 |
| `sqlitepgq/src/catalog.rs` `table_columns`, `canonical_table_name`, `foreign_keys`, `check_edges_complete` (SQL part) | `sqlitepgq/src/infrastructure/sqlite_schema.rs` (`SqliteSchemaIntrospector`) | Host / infrastructure | R3 |
| `sqlitepgq/src/catalog.rs` `SCHEMA`, `catalog_exists`, `graph_exists`, `store_graph`, `delete_graph`, `load_graph`, `list_graphs`, `with_savepoint` | `sqlitepgq/src/infrastructure/sqlite_catalog_repository.rs` (`SqliteGraphCatalogRepository: GraphCatalogRepository`) | Host / infrastructure | R3 |
| `sqlitepgq/src/catalog.rs` `execute_ddl`, `drop_graph` | `sqlitepgq/src/application/catalog_service.rs` (`CatalogService`), publishes events | Host / application | R3 |
| `sqlitepgq/src/catalog.rs` | thin shim: `pub use` of the functions above with the old signatures (`&Connection`, `Result<_, String>`) | compatibility | R3 |
| `sqlitepgq/src/lib.rs` `plan_query` | `application/query_service.rs` | Host / application | R4 |
| `sqlitepgq/src/lib.rs` `ENGINE`, `current_engine`, `set_engine`, `parse_engine`, `engine_name`, `init_engine_from_env`, `options` | `application/engine_setting.rs` (state may be per connection after phase 2) | Host / application | R4 |
| `sqlitepgq/src/lib.rs` `PgqError`, `user_err`, `guard`, `text_arg` | `interface/ffi.rs` | Host / interface | R4 |
| `sqlitepgq/src/lib.rs` `register` (scalar functions), `splice_json`, `json_arr` | `interface/functions.rs` | Host / interface | R4 |
| `sqlitepgq/src/lib.rs` entry points | stay in `lib.rs` | Host / interface | — |
| `sqlitepgq/src/vtabs.rs` | `interface/vtabs.rs` | Host / interface | R4 |
| `sqlitepgq/src/csr_cache.rs`, `conn.rs`, `stream.rs` | `infrastructure/{csr_cache,conn_state,stream}.rs`; CSR lookup publishes `DataChanged`; DDL call sites use `execute_ddl_with(.., &host_event_bus(&st))` | Host / infrastructure | R4 |
| — | `infrastructure/events.rs` (`host_event_bus`, `ConnStateInvalidator`) | Host / infrastructure | R3 |
| `pgq-planner/src/lib.rs` (`Engine`, `Options`, `Plan`, `ColumnInfo`, `PlanError`, `Binder`, `Scope`, `plan`, `render_combo`) | `options.rs`, `plan.rs`, `error.rs`, `binder.rs`, `scope.rs`, `render.rs` | Query Planning | R5 |
| `pgq-parser/src/lib.rs` `ParseError` | `pgq-parser/src/error.rs` | Query Language | R5 |
| `pgq-csr/src/lib.rs` | `csr.rs`, `searcher.rs`, `error.rs`, `hash.rs` (all-shortest stays in `dag.rs`; `weighted.rs`, `paths.rs` already existed) | Traversal | R6 |

## Status

| Step | State |
|--|--|
| R1 `pgq-catalog`, `arch-tests` | done |
| R2 planner on `pgq_catalog` model | done; planner uses `VertexTableId` and the name newtypes, the serde bridge is removed |
| R3 repository, introspector, definition service, catalog service, event wiring | done; `catalog.rs` is a facade with the old signatures |
| R4 host modules | done; `application/{catalog_service,query_service,engine_setting}`, `infrastructure/{conn_state,csr_cache,stream,events,...}`, `interface/{ffi,functions,vtabs,entry}`; DDL functions publish through `host_event_bus`, the CSR cache publishes `DataChanged` |
| R5 planner/parser split | done; planner `options/plan/error/sql/binder/scope/render`, parser `error.rs` |
| R6 `pgq-csr` split | done; `csr`, `searcher`, `error`, `hash` split out of `lib.rs` (now docs + re-exports + unit tests); `dag`, `labels`, `paths`, `spec`, `weighted` unchanged; public API identical |

## Steps

- **R1, now (new files only):** create `pgq-catalog` with names/ids newtypes, model, events/bus, errors, ports, in-memory repository and unit tests; create `crates/arch-tests`; add both to the workspace. No existing file changes except `Cargo.toml` (members).
- **R2 (touches `pgq-planner/src/catalog.rs`, `Cargo.toml` of planner; small fix-ups in planner `lib.rs` where `String` fields became newtypes):** model moves to `pgq-catalog`, planner re-exports.
- **R3 (touches `sqlitepgq/src/catalog.rs`, `csr_cache.rs`, the two `csr_cache::clear` call sites):** repository, introspector, definition service, catalog service, event bus.
- **R4 (touches `sqlitepgq/src/lib.rs`, `vtabs.rs`):** move to `application/`, `infrastructure/`, `interface/`.
- **R5 (touches `pgq-planner/src/lib.rs`, `pgq-parser/src/lib.rs`):** mechanical module split.
- **R6 (touches `pgq-csr/src/lib.rs`):** mechanical module split.

## Coordination

| Files | Owner during phase 2 | When the architect edits them |
|--|--|--|
| `crates/pgq-catalog/**`, `crates/arch-tests/**`, `docs/ddd/**`, `docs/adr/**`, workspace `Cargo.toml` members list | architect | now |
| `pgq-planner/src/catalog.rs` | core_extension_builder | R2, after agreement (the file is small and rarely touched by feature work) |
| `sqlitepgq/src/catalog.rs`, `csr_cache.rs` | core_extension_builder | R3, after agreement |
| `sqlitepgq/src/{lib,vtabs}.rs`, `pgq-planner/src/lib.rs`, `pgq-parser/**` | core_extension_builder | R4/R5, after the owner reports phase-2 work done |
| `pgq-csr/**`, `bench/**` | csr_bench_builder | R6, after the owner reports done |
| `tests/**` | test_harness_builder | never (only read; run `tests/run_all.sh`) |

New feature code written during phase 2 should already follow the target: new caches subscribe to domain events instead of being cleared ad hoc, new catalog SQL goes through the repository, new domain types avoid SQLite types.

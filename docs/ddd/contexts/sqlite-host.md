# SQLite Host Integration

Crate: `crates/sqlitepgq` (cdylib + rlib). Responsibility: make the domain available inside SQLite. It is the anti-corruption layer between the SQLite C API (via `rusqlite`) and the domain crates, and it hosts the application layer (use cases).

## Layers inside the crate

| Layer | Module | May use `rusqlite` | Contents |
|--|--|--|--|
| application | `application/` | no | `CatalogService` (create / drop / execute DDL / describe / list), `QueryService` (resolve graph name, load graph, plan), `EngineSetting` (parse/format engine names), `AppError` |
| infrastructure | `infrastructure/` | yes | `SqliteGraphCatalogRepository` (the `_pgq_*` tables incl. `_pgq_meta`, schema upgrade, savepoints, `validity()`), `SqliteSchemaIntrospector` (`pragma_table_info`, `pragma_foreign_key_list`, `sqlite_master`, dangling-edge check), `ConnStateInvalidator` + `host_event_bus(&st)` (event wiring), `conn_state.rs` (`ConnState`), `csr_cache.rs` and `stream.rs` |
| interface | `interface/` | yes | `functions.rs` (scalar functions), `vtabs.rs` (`graph_table_json`, `graph_table`, `pgq_graphs`, `pgq_bfs`, `pgq_paths`), `ffi.rs` (panic guard, `user_err`, argument helpers), `entry.rs` (extension entry points) |

## Aggregates and repositories

None of its own. It implements the catalog's ports:

- `SqliteGraphCatalogRepository<'c>` over `&'c rusqlite::Connection`: creates the catalog tables on first save; `save`/`delete` run in a savepoint; JSON columns keep their current format.
- `SqliteSchemaIntrospector<'c>`.

## Per-connection state and domain events

`ConnState` (one `Arc` per connection, held by every function closure and vtab aux, dropped when the connection closes) owns the engine setting, the plan cache and the CSR cache. Correctness does not depend on events: cached plans are validated against `(schema_version, catalog rev)` (`_pgq_meta.rev` is bumped by every catalog change, so other connections see it too), and CSRs against `DataVersion`.

Domain events add immediate, explicit eviction on the connection that made the change:

- `host_event_bus(&st)` builds an `EventBus` with `ConnStateInvalidator(st)`;
- `Graph*` events: `st.invalidate(Some(graph))` and clear the connection's CSRs;
- `DataChanged { from, to }`: clear CSRs; clear plans if the schema version moved. Published by the CSR cache lookup when it sees a new `DataVersion` (step R4).

`catalog::execute_ddl_with` / `drop_graph_with` take the publisher; the old `execute_ddl` / `drop_graph` publish nothing (rev-based validation still applies).

## Errors

The interface maps `CatalogError`, `ParseError`, `PlanError`, `CsrError` and `AppError` to `rusqlite::Error::UserFunctionError` with the domain message, and panics to `Error::ModuleError("sqlitepgq: internal error in ...")`.

## Target layout

```
src/lib.rs                                  composition root: mod decls, register(), register_with(), plan_query_with(), compat re-exports (conn, csr_cache)
src/application/mod.rs
src/application/catalog_service.rs          from catalog.rs: execute_ddl, drop_graph (logic), events
src/application/query_service.rs            from lib.rs: plan_query
src/application/engine_setting.rs           from lib.rs: parse_engine, engine_name, current/set engine state
src/infrastructure/mod.rs
src/infrastructure/sqlite_catalog_repository.rs   from catalog.rs: SCHEMA, store/load/list/delete, savepoint
src/infrastructure/sqlite_schema.rs         from catalog.rs: table_columns, canonical_table_name, foreign_keys
src/infrastructure/csr_cache.rs             from csr_cache.rs (publishes DataChanged)
src/infrastructure/events.rs                host_event_bus, ConnStateInvalidator
src/infrastructure/conn_state.rs            from conn.rs (ConnState: engine, plan cache, CSR cache)
src/infrastructure/stream.rs                from stream.rs
src/interface/mod.rs
src/interface/ffi.rs                        from lib.rs: guard, user_err, PgqError, text_arg
src/interface/functions.rs                  from lib.rs: register() of scalar functions, pgq_path helpers
src/interface/vtabs.rs                      from vtabs.rs
src/interface/entry.rs                      from lib.rs: sqlite3_sqlitepgq_init, sqlite3_extension_init
src/catalog.rs                              compatibility facade (old free functions + *_with variants taking an EventPublisher)
```

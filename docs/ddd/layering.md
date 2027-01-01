# Layering rules

```
  interface       (SQL surface: functions, vtabs, entry point, panic guard)   sqlitepgq::interface
      |
  application     (use cases: CatalogService, QueryService, EventBus)         sqlitepgq::application
      |
  domain          (models, domain services, ports, events, errors)            pgq-catalog, pgq-parser,
      ^                                                                       pgq-planner, pgq-csr
      |  implements ports
  infrastructure  (SQLite adapters: repository, schema introspector,          sqlitepgq::infrastructure
                   CSR cache, data-change detector)
```

Dependencies point inward, towards the domain. Infrastructure implements domain ports (dependency inversion), so the domain never names it.

## Rules

1. **Domain crates are SQLite-free.** `pgq-catalog`, `pgq-parser`, `pgq-planner` and `pgq-csr` must not depend, directly or transitively, on `rusqlite`, `libsqlite3-sys` or any `sqlite*` crate, and their sources must not mention `rusqlite`, `ffi::` or `sqlite3_` APIs. Allowed dependencies: `std`, `serde` (catalog and planner, for the persisted and described JSON form), the other domain crates per the context map, and dev-dependencies such as `proptest`.
2. **Domain crate graph is acyclic and fixed:** `pgq-parser` → nothing; `pgq-csr` → nothing; `pgq-catalog` → `pgq-parser`; `pgq-planner` → `pgq-parser`, `pgq-catalog`. `pgq-csr` must not depend on the other domain crates and vice versa.
3. **Application is SQLite-free too.** `sqlitepgq/src/application/**` must not `use rusqlite` or `crate::infrastructure`/`crate::interface`. Use cases take ports (`&dyn GraphCatalogRepository`, `&dyn SchemaIntrospector`, `&dyn EventPublisher`) as parameters.
4. **Infrastructure owns SQLite.** All SQL against the catalog tables and `PRAGMA`s live in `sqlitepgq/src/infrastructure/**`. Only the SQLite catalog repository reads or writes `_pgq_*`.
5. **Interface is thin.** `sqlitepgq/src/interface/**` converts SQLite arguments to primitives, wires adapters to application services, converts domain errors to `rusqlite::Error`, and wraps everything in the panic guard. No business rules.
6. **Domain errors are typed.** Each context has its own error enum (`CatalogError`, `ParseError`, `PlanError`, `CsrError`). Strings appear only at the interface boundary. Display texts are user-facing and stable (tests compare them).
7. **Cache invalidation goes through domain events.** Code that changes the catalog publishes `GraphCreated`/`GraphReplaced`/`GraphDropped`; data changes are observed as `DataChanged`. The per-connection caches subscribe through `ConnStateInvalidator`; the DDL functions publish through `host_event_bus(&st)` and the CSR cache publishes `DataChanged` when it sees a new `DataVersion`. Explicit `pgq_cache_clear()` is the only other eviction path. Cached entries are additionally validated against `(schema_version, catalog rev)` and `DataVersion`, because changes made by other connections never reach this process's bus.

## Enforcement

`crates/arch-tests` (workspace member, test-only) checks rules 1 to 4 (plus inward-pointing host layers) on every `cargo test`:

- reads `Cargo.lock`, computes the transitive dependency closure of each domain crate, and fails if any SQLite crate is reachable;
- checks the allowed direct dependency edges between workspace crates (rule 2);
- scans `crates/{pgq-catalog,pgq-parser,pgq-planner,pgq-csr}/src` and `crates/sqlitepgq/src/application` for forbidden identifiers (`rusqlite`, `libsqlite3`, `ffi::`, `sqlite3_`);
- scans `crates/sqlitepgq/src` outside `infrastructure/` for the catalog table names (`_pgq_graph`, `_pgq_vertex`, `_pgq_edge`, `_pgq_label`, `_pgq_meta`) in non-comment code;
- checks that `infrastructure/` does not use `crate::interface` or the `crate::catalog` facade (dependencies point inwards);
- checks that raw C API use (`ffi::`, `extern "C"`) appears only in `interface/` and `infrastructure/stream.rs`.

Known gap: rules 5 and 6 are reviewed, not tested. The compatibility facade (`catalog.rs`) and `ConnState::plan` still return `Result<_, String>`; the typed `AppError` is converted with `String::from` at those seams.

# Bounded contexts and context map

| Context | Crate / module | Kind | Depends on |
|--|--|--|--|
| Graph Catalog | `crates/pgq-catalog` | core domain, pure Rust | Query Language (DDL AST only) |
| Query Language | `crates/pgq-parser` | supporting domain, pure Rust | nothing |
| Query Planning | `crates/pgq-planner` | core domain, pure Rust | Query Language, Graph Catalog |
| Traversal | `crates/pgq-csr` | core domain, pure Rust | nothing |
| SQLite Host Integration | `crates/sqlitepgq` | application + infrastructure (anti-corruption layer) | all four, plus `rusqlite` |

```
                    +-------------------+
                    |  Query Language   |  published language: AST
                    |   (pgq-parser)    |  (GraphTableQuery, CreateGraph)
                    +---------+---------+
                 U            |            U
           +------------------+------------------+
           | D (conformist)                       | D (conformist)
 +---------v---------+   U            D  +--------v----------+
 |   Graph Catalog   +------------------>+  Query Planning   |
 |   (pgq-catalog)   |  shared model:    |   (pgq-planner)   |
 +---------+---------+  PropertyGraph    +--------+----------+
           |  ports:                              |  QueryPlan (SQL text +
           |  GraphCatalogRepository,             |  pgq_bfs calls)
           |  SchemaIntrospector,                 |
           |  EventPublisher                      |
 +=========v======================================v===========+
 |            SQLite Host Integration (sqlitepgq)              |
 |  application:    CatalogService, QueryService, EventBus     |
 |  infrastructure: SqliteGraphCatalogRepository,              |
 |                  SqliteSchemaIntrospector, ConnState        |
 |                  (plan + CSR cache), ConnStateInvalidator   |
 |  interface:      scalar functions, vtabs, panic guard  [ACL]|
 +=============================+===============================+
                               | D (ACL: translates rowids /
                               |    edge SQL rows -> i64 keys,
                               |    ordinals -> edge rowids)
                     +---------v---------+
                     |     Traversal     |  open host service:
                     |     (pgq-csr)     |  Csr, Searcher, PathQuery
                     +-------------------+
                               ^
                    SQLite C API (rusqlite / FFI) sits *below* the host
                    context; no other context sees it.
```

U = upstream, D = downstream.

## Relationships

- **Query Language → Graph Catalog, Query Planning: published language, conformist.** The AST is the contract. Catalog consumes only the DDL part (`CreateGraph`, `VertexTableDef`, `EdgeTableDef`, `PropertiesDef`); planning consumes the query part. Neither redefines it.
- **Graph Catalog → Query Planning: shared model (customer/supplier).** `PropertyGraph` and its entities are defined once in `pgq-catalog`. The planner reads it and never mutates it. `pgq-planner` re-exports the types for backwards compatibility.
- **Graph Catalog → Host: ports and adapters.** The catalog defines `GraphCatalogRepository`, `SchemaIntrospector` and `EventPublisher` traits; the host implements them on SQLite.
- **Traversal → Host: open host service, consumed through an ACL.** `pgq-csr` knows nothing about SQL, rowids, labels or graphs. The host's `pgq_bfs` vtab and `CsrCache` translate edge-query rows into `(i64, i64)` pairs and edge ordinals back into edge rowids.
- **Planning → Traversal: no direct dependency.** A plan that needs the CSR engine emits a `pgq_bfs(edge_sql, ...)` call in its SQL. The coupling is the SQL contract of `pgq_bfs`, owned by the host. This keeps planning pure and lets SQLite drive execution.
- **SQLite → Host: anti-corruption layer.** Raw `rusqlite`/`ffi` types (`Connection`, `Context`, `ValueRef`, `sqlite3_vtab`, `Error`) stay in `sqlitepgq::infrastructure` and `sqlitepgq::interface`. The application layer and all other crates see only domain types and `String`/`i64` primitives.

## PathMode in two contexts

`PathMode` appears in Query Language (syntax: `TRAIL`, `ACYCLIC`, ...) and in Traversal (enumeration semantics). They are separate types on purpose: Traversal must not depend on the parser. The planner/host maps one to the other. This is the only deliberate duplication across contexts.

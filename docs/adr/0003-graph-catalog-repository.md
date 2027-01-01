# 3. Explicit GraphCatalogRepository over the _pgq_* tables

Date: 2026-12-31. Status: accepted.

## Context
Catalog reads and writes were free functions taking `&Connection` and returning `Result<_, String>`, called from several places.

## Decision
`pgq-catalog` defines `trait GraphCatalogRepository { exists, load, save, delete, list, names }` returning `CatalogError`. `SqliteGraphCatalogRepository` is the only code that knows the `_pgq_graph`, `_pgq_vertex`, `_pgq_edge` and `_pgq_label` tables. `save` and `delete` are atomic (savepoint). An `InMemoryGraphCatalogRepository` exists for tests. The persisted format (columns, JSON encodings) is unchanged, so existing database files keep working.

## Consequences
Use cases (`CatalogService`) are written against the trait and are SQLite-free. The architecture test rejects `_pgq_*` table SQL outside `infrastructure/`.

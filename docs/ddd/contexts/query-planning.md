# Query Planning

Crate: `crates/pgq-planner`. Responsibility: turn a graph query plus a property graph into a query plan (SQL text for SQLite to run). Pure; it never executes SQL.

## Model

| Kind | Types |
|--|--|
| Input | `GraphTableQuery` (from Query Language), `PropertyGraph` (from Graph Catalog), `Options` |
| Value objects | `Engine::{Auto, Cte, Csr}`, `Options { engine, cte_max_hops, max_combinations }`, `ColumnInfo`, `Plan` (= **Query Plan**: `sql`, `columns`, `uses_csr`, `uses_cte`) |
| Internal entities (per planning run) | `Binder` (variables, edge occurrences, path variables, candidate tables), `Combo` (table combination), `Scope` (rendering scope) |
| Domain services | `plan(graph, query, opts)`, `plan_text(graph, text, opts)`; `EnginePolicy::choose(engine, quantifier, opts)` (the auto rule) |
| Domain errors | `PlanError` |

The planner treats the property graph as read-only. Planning is deterministic: the same input always gives the same SQL (golden tests depend on it, and the plan cache uses this).

## Collaboration with Traversal

Key-space traversal (plans/core.md §6): when a destination vertex is used only through its rowid key, the plan reads it straight from the traversal (`_qN.d`) and does not join its table. The edge query then carries a `-- pgq:targets <vertex rowid query>` marker (`TARGETS_MARKER`). This is part of the published language between Query Planning and Traversal: the CSR builder (infrastructure) loads that set, and the vtabs report only destinations in it, which preserves the semantics of the omitted join.


A plan that uses the CSR engine calls the host's `pgq_bfs(edge_sql, source, min_len, max_len, want_paths, id_div)` table-valued function in the generated SQL. The planner depends on that SQL contract, not on `pgq-csr`.

## SQL rendering helpers

`qi`, `qs`, `qtable` (identifier / literal quoting) belong to planning (they build SQL text). Target: `pgq_planner::sql`. They stay re-exported from the crate root.

## Target layout

```
src/lib.rs        plan(), plan_text(), re-exports (catalog::* re-exports the pgq_catalog model)
src/catalog.rs    pub use pgq_catalog::{model,names}::* + sql helpers (compatibility path)
src/options.rs    Engine, Options
src/plan.rs       Plan, ColumnInfo
src/error.rs      PlanError
src/sql.rs        qi, qs, qtable
src/binder.rs     Binder, Var, EdgeOcc, PathVar, VCand, Orient, EdgeChoice, Combo
src/scope.rs      Scope, expression rewriting (refs, split_conjuncts, tok_sql), PATH_FUNCS, ColSpec
src/render.rs     render_combo(), CTE / CSR generation, selectors/modes, key_eq, join_and
src/tests.rs
```

The split of `lib.rs` into `binder` / `scope` / `render` is mechanical and is done only when nobody else is editing `lib.rs`.

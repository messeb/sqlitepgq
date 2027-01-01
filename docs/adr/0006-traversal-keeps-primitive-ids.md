# 6. Traversal keeps primitive i64 vertex keys at its API

Date: 2026-12-31. Status: accepted.

## Context
DDD favours newtypes for identifiers. `pgq-csr` is a hot, generic algorithm library whose keys are rowids or encoded node ids (`rowid * K + table`), built by the host from arbitrary edge SQL (`pgq_bfs(edge_sql, ...)`).

## Decision
`pgq-csr` keeps `i64` vertex keys and `usize` edge ordinals in its public API. It has no notion of labels or tables, so a typed key would carry no extra meaning, and the translation from SQL values happens once in the host's ACL (`pgq_bfs` vtab, `CsrCache`).

## Consequences
No wrapper overhead or API churn in the algorithm crate. If a second consumer appears, typed keys can be added as a thin layer without breaking this API.

# 1. Bounded contexts map to crates

Date: 2026-12-31. Status: accepted.

## Context
The codebase already had four crates, but the property-graph model lived in `pgq-planner` and its validation and storage lived in `sqlitepgq/src/catalog.rs`, mixed with SQLite calls. Nothing stopped SQLite types from leaking into the pure crates.

## Decision
Each bounded context is a crate: Graph Catalog = `pgq-catalog` (new), Query Language = `pgq-parser`, Query Planning = `pgq-planner`, Traversal = `pgq-csr`, SQLite Host Integration = `sqlitepgq`. Layers inside the host crate are modules (`application`, `infrastructure`, `interface`). Crate boundaries are the hard boundaries the compiler enforces; module boundaries are enforced by the architecture tests.

## Consequences
- The planner depends on the catalog model, not the other way round; `pgq-planner` re-exports the model so existing imports keep working.
- One extra crate to build. Compile times are unaffected in practice (`pgq-catalog` is small).

# Domain-Driven Design for SQLitePGQ

- [glossary.md](glossary.md): ubiquitous language (terms, events, words we avoid)
- [context-map.md](context-map.md): bounded contexts and how they relate
- [layering.md](layering.md): domain / application / infrastructure / interface rules and how they are enforced
- Contexts: [Graph Catalog](contexts/graph-catalog.md), [Query Language](contexts/query-language.md), [Query Planning](contexts/query-planning.md), [Traversal](contexts/traversal.md), [SQLite Host Integration](contexts/sqlite-host.md)
- [refactoring-plan.md](refactoring-plan.md): current module → target module, steps, file ownership
- Decisions: [../adr/](../adr/)

Summary: four SQLite-free domain crates (`pgq-catalog`, `pgq-parser`, `pgq-planner`, `pgq-csr`) and one host crate (`sqlitepgq`) that contains the application layer (use cases against ports), the infrastructure (SQLite repository, schema introspector, caches) and the interface (SQL functions and virtual tables, the anti-corruption layer over the FFI). Catalog changes and data changes are domain events; caches subscribe to them.

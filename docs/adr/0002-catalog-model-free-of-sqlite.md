# 2. Graph definition is resolved in the domain through a SchemaIntrospector port

Date: 2026-12-31. Status: accepted.

## Context
`resolve_graph` validated DDL and inferred keys while running `PRAGMA table_info` / `foreign_key_list` inline, so catalog rules could only be tested with a live SQLite database.

## Decision
`pgq-catalog::GraphDefinitionService` owns the rules (unique names and labels, key inference, endpoint checks, property lists). It reads the schema through the `SchemaIntrospector` trait. `sqlitepgq::infrastructure::SqliteSchemaIntrospector` implements it with PRAGMAs. `pgq-catalog` depends on `pgq-parser` for the DDL AST (published language, conformist) and on `serde`; it must not depend on SQLite.

## Alternatives
- Keep validation in the host: simplest, but the core rules stay untestable without SQLite and mixed with FFI code.
- Own DDL AST in the catalog: duplicates the parser's types.

## Consequences
Catalog rules have pure unit tests with a fake introspector. Error messages must remain byte-identical because the golden and differential tests compare them.

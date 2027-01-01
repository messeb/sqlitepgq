# 5. Case-insensitive newtypes for names, index newtypes for element ids

Date: 2026-12-31. Status: accepted.

## Context
Graph names, labels, element names and columns were plain `String`s compared with `eq_ignore_ascii_case` all over the code. Endpoints referenced vertex tables by bare `usize`.

## Decision
`GraphName`, `ElementName`, `Label`, `TableName`, `SchemaName`, `ColumnName`, `PropertyName` are newtypes over `String` with ASCII case-insensitive `PartialEq`/`Eq`/`Hash`, the original spelling kept for `Display`, `Deref<Target = str>`, `From<&str>`/`From<String>`, and `#[serde(transparent)]`. `VertexTableId(usize)` / `EdgeTableId(usize)` identify element tables within the aggregate and are also `serde(transparent)`.

## Consequences
- The persisted JSON and `pgq_describe_graph` output stay the same.
- `Deref<Target = str>` keeps most planner code compiling; places that need a `String` call `.to_string()`.
- Comparing a newtype to a `&str` is case-insensitive by design (`impl PartialEq<str>`), which matches SQLite identifier semantics.

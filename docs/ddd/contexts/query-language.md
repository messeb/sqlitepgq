# Query Language

Crate: `crates/pgq-parser`. Responsibility: the SQL/PGQ text syntax (DuckPGQ dialect) and its abstract syntax tree. It knows nothing about catalogs, tables or SQLite.

## Model

The AST is a tree of value objects (immutable after parsing, `Clone + PartialEq`). There are no aggregates or repositories: the context is stateless.

| Kind | Types |
|--|--|
| Statements | `Statement::{CreateGraph, DropGraph}` |
| Graph definition (DDL) | `CreateGraph`, `VertexTableDef`, `EdgeTableDef`, `EndpointDef`, `PropertiesDef` |
| Queries | `GraphTableQuery`, `PathPattern`, `NodePattern`, `EdgePattern`, `ColumnItem` |
| Value objects | `Direction`, `Quantifier { min, max }`, `PathPrefix` (path selector), `PathMode`, `Expr` (balanced token list), `Tok`, `TokKind` |

## Domain services

- `parse_statement(&str) -> Result<Statement, ParseError>` (DDL)
- `parse_query(&str) -> Result<GraphTableQuery, ParseError>`
- `tokenize(&str)` (lexer; used by the planner to rewrite expressions)

## Domain errors

`ParseError { message, offset, line, column }`, rendered as `... at line L, column C`.

## Published language

The AST is the contract consumed by Graph Catalog (DDL part) and Query Planning (query part). Changes to it are API changes for both. The planned `ast::{ddl, query}` module split makes the two halves explicit.

## Target layout

```
src/lib.rs        facade: parse_statement, parse_query, re-exports
src/lexer.rs      Tok, TokKind, tokenize
src/ast.rs        -> ast/mod.rs + ast/ddl.rs (CreateGraph & co.) + ast/query.rs (patterns)   [optional, after phase 2]
src/parser.rs     recursive-descent parser
src/error.rs      ParseError (moved out of lib.rs)
```

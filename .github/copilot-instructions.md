# Copilot Instructions

## Project Overview

SQLitePGQ is a loadable SQLite extension that runs SQL/PGQ property-graph queries over existing tables. SQLite has no parser extension API, so queries are passed as strings.

## Tech Stack

- Language: Rust (version in `rust-toolchain.toml`), Python for differential tests and benchmarks
- Key dependencies: rusqlite (`loadable_extension`, `vtab`), serde, proptest; DuckDB + DuckPGQ as the test reference

## Code Conventions

- Domain crates (`pgq-parser`, `pgq-catalog`, `pgq-planner`, `pgq-csr`) must not depend on or mention SQLite APIs. `crates/arch-tests` enforces this. The rules are in `docs/ddd/layering.md`.
- Use the terms in `docs/ddd/glossary.md`.
- Every SQLite callback runs inside the panic guard. Never let a panic cross the FFI boundary.
- Quote every identifier that goes into generated SQL.
- Error texts are user-facing and compared in tests. Keep them stable.

## Testing

- `cargo test --workspace`: unit, property, architecture and golden end-to-end tests
- `tests/run_all.sh`: differential corpus, robustness checks and fuzzing; needs a release build
- Quantifier and selector tests must cover both engines, `cte` and `csr`

## Important Context

- An unbounded `WALK` with multi-path selectors works only with `csr`. This is a documented limit, not a bug.
- Plans and CSR graphs built inside an open transaction are not cached, so a rollback cannot leave stale entries.
- SQLite rowids start at 1, DuckDB rowids at 0. The harness accounts for this.

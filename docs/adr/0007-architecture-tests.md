# 7. Dependency rules are enforced by tests in the workspace

Date: 2026-12-31. Status: accepted.

## Context
Layering rules in documents erode. Cargo prevents cycles but not "domain crate pulls in rusqlite".

## Decision
A test-only workspace crate `crates/arch-tests` runs with `cargo test`. It parses `Cargo.lock` (no network, no extra dependencies), computes each domain crate's transitive dependencies, and fails if any `rusqlite`/`libsqlite3-sys`/`sqlite*` crate is reachable or if a workspace edge is not in the allowed list. It also scans domain and application sources for SQLite identifiers and checks that `_pgq_*` table SQL appears only under `sqlitepgq/src/infrastructure/`.

## Consequences
A new dependency edge needs a conscious change to the allowed list in the test. The source scan is textual (comments that mention `rusqlite` in domain code are also rejected, which is acceptable).

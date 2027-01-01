# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/) and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2027-01-01

### Added

- Property graphs over existing tables with `CREATE PROPERTY GRAPH`, stored in the database file
- `MATCH ... COLUMNS (...)` through `graph_table_json` and the `graph_table` virtual table
- Quantified paths, path selectors, path modes and weighted paths
- Two engines for quantified edges: `WITH RECURSIVE` (`cte`) and native CSR search (`csr`)
- Per-connection plan and CSR caches
- Differential tests against DuckDB + DuckPGQ and a brute-force path oracle
- CI, dependency checks and community files
- Docker image for testing, with a `sqlite3` shell and a libSQL server
- Release workflow for prebuilt libraries and a Docker Hub image

### Changed

- `graph_table` can no longer be used in persistent views and triggers
- Bind parameters inside a graph query are an error; they were silently treated as NULL

### Fixed

- Wrong or missing rows with filters on `graph_table` under other collations, and with negative rowids in paths over several vertex tables
- Stale `csr` results after another connection changed an attached database
- A transaction left open when `pgq_create_graph` hit a busy database
- Process crash when a `graph_table` read itself, and when the extension was loaded into a SQLite older than 3.45.3
- `pgq_cache_stats()` and `pgq_describe_graph()` failed on strict SQLite builds such as Ubuntu's

### Security

- A string literal in a graph query could run arbitrary SQL
- `pgq_bfs` and `pgq_paths` accepted statements that write

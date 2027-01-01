# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| latest `main` (0.1.x) | ✅ |
| older | ❌ |

## Reporting a vulnerability

**Do not open a public issue for a security problem.**

Use [GitHub Private Vulnerability Reporting](https://github.com/messeb/sqlitepgq/security/advisories/new). If the form is not available, contact the maintainer, [@messeb](https://github.com/messeb), directly. Include a description, steps to reproduce, and the potential impact. Do not include real database contents.

## Scope notes

The extension runs inside the process that loads it. Query strings passed to `graph_table_json`, `graph_table` and `pgq_to_sql` may contain arbitrary SQLite expressions, and `pgq_bfs` and `pgq_paths` take SQL text. Treat these arguments like SQL: never build them from untrusted input.

## Known limitations

- Native path searches (`csr`) do not react to `sqlite3_interrupt()`. `max_paths` counts only the paths that are returned, so a search that finds few paths on a dense graph can run for a long time.
- A very large lower bound, such as `{10000000,}`, allocates memory outside SQLite's `hard_heap_limit`.
- A `graph_table` stored in a database file runs its query when it is read. Do not query such tables in files from untrusted sources.

Bound the quantifiers and check the input if other people can influence your queries.

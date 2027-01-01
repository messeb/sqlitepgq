# 8. Key-space target query is a separate argument

Date: 2027-01-01. Status: accepted.

## Context
When a destination vertex is used only through its rowid key, the plan skips the join to its table. The traversal must then drop destinations without a vertex row. The planner passed the query for the valid rowids inside the edge SQL, after a `-- pgq:targets` comment, and the CSR cache split the text at that marker. Edge SQL contains literals from the user's query, so a correctly escaped string could imitate the marker and run arbitrary SQL.

## Decision
`pgq_bfs` and `pgq_paths` take the rowid query as an optional last argument, `targets_sql`. Edge SQL is never split or parsed. Both queries must be read-only.

## Consequences
The CSR cache key is the pair (edge SQL, targets SQL). Control data between planner and traversal always travels in its own argument, never inside SQL text. `tests/robustness2.py` covers this with `safe_literal_is_not_sql`.

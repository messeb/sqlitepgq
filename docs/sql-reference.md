# SQL reference

## Objects

| Object | Kind | Description |
|--|--|--|
| `pgq_version()` | scalar | Extension version |
| `pgq_create_graph(ddl)` | scalar | Runs `CREATE [OR REPLACE] PROPERTY GRAPH [IF NOT EXISTS] ...` (also accepts `DROP PROPERTY GRAPH`). Validates tables, key columns and labels. |
| `pgq_drop_graph(name [, if_exists])` | scalar | Removes a graph from the catalog. Base tables are untouched. |
| `pgq_graphs` | table | `name, vertex_tables, edge_tables, labels, ddl, created_at` |
| `pgq_describe_graph(name)` | scalar | Resolved catalog entry as JSON (tables, keys, properties, labels) |
| `pgq_to_sql(graph, query [, engine])` | scalar | The SQL generated for a query |
| `graph_table_json(graph, query [, engine])` | table-valued | Column `value`: one JSON object per result row, keyed by column name |
| `graph_table` | vtab module | `CREATE VIRTUAL TABLE t USING graph_table(graph = g, query = '...' [, engine = csr])`. Columns come from `COLUMNS (...)`. |
| `pgq_engine([auto\|cte\|csr])` | scalar | Get or set the engine used for quantified edges on this connection. Each connection starts with env `SQLITEPGQ_ENGINE` (default `auto`). |
| `pgq_config(key [, value])` | scalar | Per-connection settings: `engine`, and `max_paths` (default 1,000,000), the per-source cap on enumerated paths for path selectors and modes. Exceeding it is an error rather than a silent truncation. |
| `pgq_cache_stats()` | scalar | JSON `{plans, hits, misses, csr_graphs, csr_edges, engine, max_paths}` for this connection |
| `pgq_cache_clear()` | scalar | Drops this connection's cached plans and CSR graphs |
| `pgq_bfs(edge_sql, source, min_len, max_len, want_paths, id_div, targets_sql)` | table-valued | Native shortest-walk BFS over `edge_sql` (`SELECT src, dst [, edge_id] ...`), with `max_len = -1` meaning unbounded. Columns: `d, len, vertices, edges`. A `d = ?` constraint (or `IN`) is pushed down as an early-exit single-target search. `targets_sql` is an optional query that returns the permitted destination ids. Used by the CSR plans and callable directly. Queries that write are rejected. |
| `pgq_paths(edge_sql, source, min_len, max_len, mode, selector, k, want_paths, id_div, edge_div, targets_sql)` | table-valued | Native path search for selectors, modes and cheapest paths. `edge_sql` returns `src, dst, edge_id [, cost]`. `mode` is `walk`, `trail`, `acyclic` or `simple`. `selector` is `all`, `any`, `any_k`, `any_shortest`, `all_shortest`, `shortest_k`, `shortest_k_groups`, `any_cheapest`, `all_cheapest` or `cheapest_k`. Columns: `d, len, cost, vertices, edges`. `d = ?` is pushed down. |

## Examples

```sql
.load ./target/release/libsqlitepgq

CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE knows  (src INTEGER, dst INTEGER, since INTEGER);

SELECT pgq_create_graph('
  CREATE PROPERTY GRAPH social
    VERTEX TABLES (person LABEL Person)
    EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                       DESTINATION KEY (dst) REFERENCES person (id)
                       LABEL Knows)');

-- A: table-valued function, one JSON object per row
SELECT value ->> '$.name' AS friend
FROM graph_table_json('social',
  'MATCH (a:Person WHERE a.name = ''Alice'')-[k:Knows]->{1,3}(b:Person)
   COLUMNS (b.name AS name)');

-- B: virtual table with real columns; constraints are pushed into the generated SQL
CREATE VIRTUAL TABLE temp.friends USING graph_table(
  graph = social,
  query = 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b)');
SELECT * FROM friends WHERE a = 'Alice';

-- Shortest paths
SELECT value FROM graph_table_json('social',
  'MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person)
   COLUMNS (b.name, path_length(p) AS hops, vertices(p) AS via)');

-- Path selectors and modes: <selector> [<mode>] [PATH | PATHS]
SELECT value FROM graph_table_json('social',
  'MATCH p = ALL SHORTEST TRAIL (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person WHERE b.id = 4)
   COLUMNS (vertices(p) AS via, edges(p) AS e)');

-- Weighted paths: a COST column in the DDL (EDGE TABLES (knows ... LABEL Knows COST since)),
-- or a per-query COST expression on the edge pattern
SELECT value FROM graph_table_json('social',
  'MATCH p = ANY CHEAPEST (a:Person WHERE a.id = 1)-[k:Knows COST k.since - 2000]->+(b:Person)
   COLUMNS (b.name, path_cost(p) AS cost, path_length(p) AS hops)');

-- Inspect
SELECT pgq_to_sql('social', 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.id, b.id)');
SELECT * FROM pgq_graphs;
SELECT pgq_drop_graph('social');
```

Graph definitions persist in catalog tables (`_pgq_graph`, `_pgq_vertex`, `_pgq_edge`, `_pgq_label`, `_pgq_meta`) in the same database file, so they survive reconnects. The query string may also be written in the full form, `FROM GRAPH_TABLE (social MATCH ... COLUMNS (...))`. In that case the graph argument of `graph_table_json` can be `NULL`.

## Rules for query strings

- Double every single quote inside the string, as in any SQL literal (`''Alice''`).
- Bind parameters (`?`, `:name`) inside a graph query are an error. Pass the whole query string as a bound argument of `graph_table_json`, or filter its result outside.
- `graph_table`, `graph_table_json`, `pgq_bfs` and `pgq_paths` can only be used directly. SQLite rejects them in persistent views and triggers.
- Graph queries can be nested up to 16 levels deep.

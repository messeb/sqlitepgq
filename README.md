<p align="center">
  <img src="docs/header.png" alt="SQLitePGQ: graph queries over your existing SQLite tables" width="800">
</p>

[![CI](https://github.com/messeb/sqlitepgq/actions/workflows/ci.yml/badge.svg)](https://github.com/messeb/sqlitepgq/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![LinkedIn: messingfeld](https://img.shields.io/badge/LinkedIn-messingfeld-0A66C2)](https://www.linkedin.com/in/messingfeld/)

SQLitePGQ is a SQLite extension that lets you ask graph questions in SQL: who is connected to whom, over how many steps, and by which shortest or cheapest path. You describe your existing tables as a graph and query them with `MATCH`, the pattern syntax of the SQL/PGQ standard. No data is copied.

## What it does

- **Graphs over existing tables.** `CREATE PROPERTY GRAPH` names your vertex and edge tables. The definition is stored in the database file.
- **Pattern matching.** Match labels, directions, filters and several patterns at once, for example `(a:Person)-[:Knows]->(b:Person)`.
- **Paths of variable length.** Follow an edge `{1,3}` times, `+` or `*`.
- **Shortest and cheapest paths.** `ANY SHORTEST`, `ALL SHORTEST`, `SHORTEST k` and `ANY CHEAPEST` with edge costs.
- **Control over repeats.** `TRAIL`, `ACYCLIC` and `SIMPLE` exclude repeated edges or vertices.
- **Two engines.** Short searches run as recursive SQL, longer ones on a native in-memory graph index. The choice is automatic.
- **Visible SQL.** `pgq_to_sql` shows what a query compiles to.

The syntax follows [DuckPGQ](https://duckpgq.org/documentation/sql_pgq/), and the results are tested against it. See the [feature matrix](docs/features.md) for details and gaps.

## Install

You need [rustup](https://rustup.rs) and SQLite 3.45.3 or newer that can load extensions. On macOS, run `brew install sqlite`, because the built-in one cannot.

```sh
git clone https://github.com/messeb/sqlitepgq.git
cd sqlitepgq
cargo build --release
```

Then load the extension in the `sqlite3` shell:

```sql
.load ./target/release/libsqlitepgq
```

Or try it in Docker, without installing Rust:

```sh
docker build -t sqlitepgq .
docker run --rm -it sqlitepgq pgq-shell
```

See [Docker](docs/docker.md) for connecting a database tool such as TablePlus. The [installation guide](docs/installation.md) covers Python, Linux and troubleshooting.

## Quick start

Create two tables and describe them as a graph:

```sql
CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE knows  (src INTEGER, dst INTEGER);
INSERT INTO person VALUES (1, 'Alice'), (2, 'Bob'), (3, 'Carol'), (4, 'Dave');
INSERT INTO knows  VALUES (1, 2), (2, 3), (3, 4);

SELECT pgq_create_graph('
  CREATE PROPERTY GRAPH social
    VERTEX TABLES (person LABEL Person)
    EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                       DESTINATION KEY (dst) REFERENCES person (id)
                       LABEL Knows)');
```

Find everyone Alice can reach, and how:

```sql
SELECT value FROM graph_table_json('social', '
  MATCH p = ANY SHORTEST (a:Person WHERE a.name = ''Alice'')-[:Knows]->+(b:Person)
  COLUMNS (b.name AS name, path_length(p) AS steps, vertices(p) AS via)');
```

```json
{"name":"Bob","steps":1,"via":[1,2]}
{"name":"Carol","steps":2,"via":[1,2,3]}
{"name":"Dave","steps":3,"via":[1,2,3,4]}
```

To get real columns instead of JSON, create a virtual table:

```sql
CREATE VIRTUAL TABLE temp.friends USING graph_table(
  graph = social,
  query = 'MATCH (a:Person)-[:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b)');

SELECT b FROM friends WHERE a = 'Alice';  -- Bob
```

## Good to know

- Queries are passed as strings, because SQLite does not let extensions add syntax.
- Graphs are read-only. Write to the underlying tables as usual.
- Treat query strings like SQL: never build them from untrusted input. See [SECURITY.md](SECURITY.md).

## Documentation

| Topic | |
| --- | --- |
| [Installation](docs/installation.md) | Build, load, troubleshoot |
| [Docker](docs/docker.md) | Test shell, TablePlus |
| [SQL reference](docs/sql-reference.md) | All functions and tables, more examples |
| [Feature matrix](docs/features.md) | Supported, partial and missing features |
| [Query semantics](docs/semantics.md) | Walks, selectors, modes, costs |
| [Engines and caching](docs/engines.md) | `cte`, `csr`, `auto`, performance |
| [Architecture](docs/ddd/README.md) | Crates, layers and design decisions |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the setup, tests and conventions, and [SUPPORT.md](SUPPORT.md) for help.

## License

[MIT](LICENSE) © [Sebastian Messingfeld](https://www.linkedin.com/in/messingfeld/)

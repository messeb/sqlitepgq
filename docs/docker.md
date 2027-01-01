# Docker

The image is for testing. It contains a `sqlite3` shell and a server for database tools, both with SQLitePGQ loaded. It is based on Ubuntu 26.04.

```sh
docker build -t sqlitepgq .
```

## Shell

```sh
docker run --rm -it sqlitepgq pgq-shell
```

This opens an in-memory database with a small demo graph called `social`. Try:

```sql
SELECT value FROM graph_table_json('social', '
  MATCH p = ANY SHORTEST (a:Person WHERE a.name = ''Alice'')-[:Knows]->+(b:Person)
  COLUMNS (b.name AS name, path_length(p) AS steps)');
```

To open a database file from the current folder:

```sh
docker run --rm -it -v "$PWD:/data" sqlitepgq pgq-shell /data/my.db
```

On Linux, add `--user "$(id -u):$(id -g)"`. The container does not run as root and could not write to your folder otherwise.

## TablePlus

SQLite has no server, and a desktop app cannot load the Linux build of the extension from a container. The image therefore runs [libSQL server](https://github.com/tursodatabase/libsql), a fork of SQLite that accepts network connections.

```sh
docker run --rm --name sqlitepgq -p 127.0.0.1:8090:8080 sqlitepgq
```

In TablePlus:

1. Create a connection of type **LibSQL**.
2. Enter the URL `http://127.0.0.1:8090`. The server needs no token.
3. Run the statements in [docker/demo.sql](../docker/demo.sql) to create the demo graph, then query it as above.

Good to know:

- The server has no password. Keep the `127.0.0.1` in the port mapping, so that only your machine can reach it.
- The server starts with an empty database, which is separate from the shell's. It cannot open an existing SQLite file this way.
- Data is lost when the container is removed. Add `-v sqlitepgq-data:/var/lib/sqld` to keep it.
- Use plain `CREATE VIRTUAL TABLE friends`, not `temp.friends`. A tool may use several connections, and temporary tables exist in only one.

# Installation

Releases on the [GitHub releases page](https://github.com/messeb/sqlitepgq/releases) include prebuilt libraries for Linux (x86_64, arm64) and macOS (arm64). Unpack the archive and continue with [Load it](#load-it). The libraries are not signed, so macOS may block a downloaded one. Remove the mark with `xattr -d com.apple.quarantine libsqlitepgq.dylib`.

For other platforms, or if there is no release yet, build from source.

## Requirements

- [rustup](https://rustup.rs). It installs the toolchain from `rust-toolchain.toml` by itself.
- SQLite 3.45.3 or newer that can load extensions:

| Platform | SQLite CLI |
| --- | --- |
| macOS | `brew install sqlite`, then use `$(brew --prefix sqlite)/bin/sqlite3`. The built-in `/usr/bin/sqlite3` cannot load extensions. |
| Debian 13, Ubuntu 26.04 or newer | `sudo apt install sqlite3`. The packages of older releases, including Ubuntu 24.04, are too old. |

## Build

```sh
git clone https://github.com/messeb/sqlitepgq.git
cd sqlitepgq
cargo build --release
```

The result is `target/release/libsqlitepgq.dylib` on macOS and `target/release/libsqlitepgq.so` on Linux. It is a single file. Copy it wherever you need it.

Windows is untested. Cargo should produce `sqlitepgq.dll` there.

## Load it

SQLite adds the file extension itself, so leave it out.

**sqlite3 CLI**

```sql
.load ./target/release/libsqlitepgq
SELECT pgq_version();
```

**Python**

```python
import sqlite3

con = sqlite3.connect("my.db")
con.enable_load_extension(True)
con.load_extension("./target/release/libsqlitepgq")
con.enable_load_extension(False)

print(con.execute("SELECT pgq_version()").fetchone())
```

This needs a Python whose `sqlite3` module allows extension loading. Homebrew's Python does. If `enable_load_extension` is missing, your build does not.

The extension is loaded per connection, so load it each time you open the database. Graph definitions are stored in the database file.

## Troubleshooting

| Message | Cause |
| --- | --- |
| `unknown command or invalid arguments: "load"` | The CLI was built without extension loading. On macOS, use Homebrew's `sqlite3`. |
| `sqlitepgq needs SQLite 3.45.3 or newer` | Use a newer `sqlite3`, or the [Docker image](docker.md). |
| `no such function: pgq_create_graph` | The extension is not loaded on this connection. |
| `unsafe use of virtual table` | A graph query was used in a view or trigger. Run it directly. |

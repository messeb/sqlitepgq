# Contributing to SQLitePGQ

## Development setup

1. Install [rustup](https://rustup.rs). It picks up the toolchain from `rust-toolchain.toml`.
2. Install a `sqlite3` CLI that can load extensions. On macOS use `brew install sqlite`, because `/usr/bin/sqlite3` cannot load extensions. Set `SQLITE3_BIN` to use a specific binary.
3. Build and test:

```sh
cargo build --release
cargo test --workspace
```

The differential tests compare results with DuckDB + DuckPGQ. They need Python (see `.python-version`) with a `sqlite3` module that allows extension loading:

```sh
python3 -m venv tests/.venv
tests/.venv/bin/pip install -r tests/requirements.txt
cargo build --release
tests/run_all.sh
```

`tests/run_all.sh` rewrites `tests/REPORT.md`. Commit the new report when the results change. See [tests/README.md](tests/README.md) for the individual suites.

## Before you open a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

1. Branch from `main`, for example `feat/my-feature`.
2. Add tests. Quantifier and path-selector cases should run under both the `cte` and the `csr` engine.
3. Update `CHANGELOG.md` under `[Unreleased]`, and `docs/features.md` if the supported syntax changes.
4. Open a pull request against `main`. CI must pass before it is merged.

## Architecture rules

The domain crates stay free of SQLite. `crates/arch-tests` enforces the rules in [docs/ddd/layering.md](docs/ddd/layering.md). Record a decision that changes the structure as a new ADR in [docs/adr/](docs/adr/).

## Commit messages

Use [Conventional Commits](https://www.conventionalcommits.org): `feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `chore:`.

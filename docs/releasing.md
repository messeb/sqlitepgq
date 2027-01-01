# Releasing

Pushing a version tag starts the [Release workflow](../.github/workflows/release.yml). It runs the full CI, then publishes:

- a Docker image for `amd64` and `arm64` on Docker Hub: `<user>/sqlitepgq`
- a GitHub release with the extension for Linux (x86_64, arm64) and macOS (arm64), checksums, and the notes from `CHANGELOG.md`

## Set up Docker Hub once

1. On Docker Hub, create the repository `sqlitepgq` and choose its visibility. If it does not exist, the first push creates it, by default as **public**.
2. On Docker Hub, open Account settings → Personal access tokens and create a token with **Read & Write** access.
3. On GitHub, open Settings → Secrets and variables → Actions and add:

| Tab | Name | Value |
| --- | --- | --- |
| Secrets | `DOCKERHUB_TOKEN` | the access token, not your password |
| Variables | `DOCKERHUB_USERNAME` | your Docker Hub user name |

Or in the terminal. The first command asks for the token, so it does not end up in your shell history:

```sh
gh secret set DOCKERHUB_TOKEN
gh variable set DOCKERHUB_USERNAME --body "<user>"
```

## Publish a version

1. Set the version in `Cargo.toml` under `[workspace.package]`, then run `cargo check` to update `Cargo.lock`.
2. In `CHANGELOG.md`, rename `[Unreleased]` to `[X.Y.Z] - YYYY-MM-DD` and add a new, empty `[Unreleased]` above it.
3. Commit, push to `main`, and wait for CI.
4. Create and push the tag:

```sh
git tag -a v0.1.0 -m "v0.1.0"
git push origin v0.1.0
```

The workflow stops before publishing if the tag does not match `Cargo.toml`, the changelog section is missing, a Docker Hub setting is missing, or a test fails.

| Tag | Docker tags | GitHub release |
| --- | --- | --- |
| `v1.2.3` | `1.2.3`, `1.2`, `latest` | latest |
| `v1.2.3-rc.1` | `1.2.3-rc.1` | pre-release |

## Try it without publishing

Start the workflow by hand with `gh workflow run release.yml`. It builds and tests everything but publishes nothing.

Do not move or reuse a published tag. Fix the problem and release the next patch version.

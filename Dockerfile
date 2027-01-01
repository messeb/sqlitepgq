# Test image: a sqlite3 shell and a libSQL server, both with SQLitePGQ loaded.
# See docs/docker.md.
FROM rust:1.101.0-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p sqlitepgq

# Pinned by digest: the version tags are built on an older Debian than `latest`.
FROM ghcr.io/tursodatabase/libsql-server:latest@sha256:3b0bca083ed804b0c916a26b0b07651432851bbe1a2deeb4a0efc15639f686c7 AS libsql

FROM ubuntu:26.04
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates sqlite3 \
  && rm -rf /var/lib/apt/lists/* \
  && useradd --system --create-home --home-dir /var/lib/sqld sqld
COPY --from=libsql /bin/sqld /usr/local/bin/
COPY --from=build /src/target/release/libsqlitepgq.so /extensions/
COPY docker/demo.sql /demo.sql
COPY docker/pgq-shell /usr/local/bin/
# the server loads only extensions whose checksum is listed in trusted.lst
RUN cd /extensions && sha256sum libsqlitepgq.so > trusted.lst
USER sqld
WORKDIR /var/lib/sqld
EXPOSE 8080
CMD ["sqld", "--http-listen-addr", "0.0.0.0:8080", "--extensions-path", "/extensions"]

# 4. Synchronous domain events drive cache invalidation

Date: 2026-12-31. Status: accepted.

## Context
`pgq_create_graph` called `csr_cache::clear(conn)` directly, `pgq_drop_graph` did not, and the CSR cache compared data versions itself. Phase 2 adds a plan cache that also has to be invalidated on DDL and data changes. Ad hoc calls do not scale and are easy to forget.

## Decision
`pgq-catalog::events` defines `DomainEvent::{GraphCreated, GraphReplaced, GraphDropped, DataChanged { from, to: DataVersion }}`, an `EventPublisher` trait, an `EventSubscriber` trait and a synchronous in-process `EventBus`. `CatalogService` publishes `Graph*` events after a successful commit. The CSR cache lookup publishes `DataChanged` when it sees a new `DataVersion` (`total_changes`, `data_version`, `schema_version`). The per-connection `ConnState` (plan cache + CSR cache) subscribes through `ConnStateInvalidator`. Buses are built per connection by `host_event_bus(&conn_state)`, so events need no connection field.

Events are the explicit eviction path, not the only correctness guarantee: cached entries are also validated against `(schema_version, catalog rev)` and `DataVersion`, because DDL and writes from other connections or processes never reach this process's bus.

## Alternatives
- SQLite update hooks: only one hook per connection (would conflict with the host app), and they miss changes from other connections.
- Async/queued events: no benefit inside a single SQLite call; synchronous delivery keeps invalidation before the next read.

## Consequences
Events are fire-and-forget and must be idempotent for subscribers. A subscriber must not call back into SQLite on the same statement.

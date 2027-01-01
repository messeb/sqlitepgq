# Graph Catalog

Crate: `crates/pgq-catalog` (target; today split between `pgq-planner/src/catalog.rs` and `sqlitepgq/src/catalog.rs`).
Responsibility: what a property graph is, which definitions are valid, and how graphs are stored and found. No SQLite.

## Aggregate: PropertyGraph

Root `PropertyGraph { name: GraphName, vertices: Vec<VertexTable>, edges: Vec<EdgeTable> }`.
Element tables are entities inside the aggregate. They are only created and changed through the root, and they are identified by their position (`VertexTableId`, `EdgeTableId`) and by `ElementName`.

Invariants (checked by `GraphDefinitionService` when a graph is defined; a stored graph always satisfies them):

1. Element names are unique within the graph (case-insensitive), across vertex tables and across edge tables separately.
2. Labels, including discriminator sub-labels, are unique within the graph (case-insensitive).
3. Every base table and every referenced column exists in the schema.
4. Every edge endpoint references a vertex table of the same graph, and source/destination key and reference column lists have equal, non-zero length.
5. Property names are unique within an element table.
6. A vertex table has a key (primary key or declared reference); `WITHOUT ROWID` tables are rejected.

The aggregate is replaced as a whole (`CREATE OR REPLACE`); there is no partial update (`ALTER PROPERTY GRAPH` is out of scope).

## Entities

| Entity | Identity | Attributes |
|--|--|--|
| `VertexTable` | `VertexTableId` (position), `ElementName` | base table (`schema`, `table`), `label`, `key`, `key_is_rowid`, `properties`, `discriminator` |
| `EdgeTable` | `EdgeTableId` (position), `ElementName` | base table, `label`, source endpoint (`src: VertexTableId`, `src_key`, `src_ref`), destination endpoint, `properties` |

## Value objects

All names are newtypes over `String`, `#[serde(transparent)]` (the persisted JSON is unchanged), compare case-insensitively (`PartialEq` / `Hash` on the ASCII-lowercased form), keep their original spelling for display, and `Deref<Target = str>`.

| Value object | Notes |
|--|--|
| `GraphName` | |
| `ElementName` | alias or table name |
| `Label` | |
| `TableName`, `SchemaName`, `ColumnName` | `SchemaName` optional; `None` means `main` |
| `PropertyName` | |
| `VertexTableId(usize)`, `EdgeTableId(usize)` | index into the aggregate's lists; `Copy` |
| `Property { name: PropertyName, column: ColumnName }` | |
| `Discriminator { column: ColumnName, sub_labels: Vec<Label> }` | bit *i* = sub-label *i* |
| `GraphSummary` | read model for `pgq_graphs`: name, vertex/edge element names, labels, DDL text, creation time |

## Domain services

- `GraphDefinitionService::define(def: &CreateGraph, schema: &dyn SchemaIntrospector) -> Result<PropertyGraph, CatalogError>`: resolves a graph definition (DDL AST) against the schema: property lists (`ARE ALL COLUMNS EXCEPT`, `NO PROPERTIES`), key inference from PK/FK for the `SOURCE v DESTINATION w` shorthand (ambiguity is an error), discriminators, and the invariants above. Pure: the schema is read only through the port.

## Ports (implemented by the host)

```rust
pub trait SchemaIntrospector {
    fn table(&self, schema: Option<&SchemaName>, table: &TableName) -> Result<TableSchema, CatalogError>;   // canonical name, columns, pk, without_rowid
    fn foreign_keys(&self, schema: Option<&SchemaName>, table: &TableName) -> Result<Vec<ForeignKey>, CatalogError>;
}

pub trait GraphCatalogRepository {
    fn exists(&self, name: &GraphName) -> Result<bool, CatalogError>;
    fn load(&self, name: &GraphName) -> Result<PropertyGraph, CatalogError>;      // GraphNotFound lists existing names
    fn save(&self, graph: &PropertyGraph, ddl: &str, replace: bool) -> Result<(), CatalogError>;  // atomic
    fn delete(&self, name: &GraphName) -> Result<bool, CatalogError>;            // atomic; false if absent
    fn list(&self) -> Result<Vec<GraphSummary>, CatalogError>;
    fn names(&self) -> Result<Vec<GraphName>, CatalogError>;
}

pub trait EventPublisher {
    fn publish(&self, event: &DomainEvent);
}
```

`InMemoryGraphCatalogRepository` (in the crate, for tests) implements the repository without SQLite.

## Domain events

`DomainEvent::{GraphCreated { graph }, GraphReplaced { graph }, GraphDropped { graph }, DataChanged { from, to }}` plus `EventBus` (synchronous, in-process, a list of `Box<dyn EventSubscriber>`). The bus implements `EventPublisher`. `DataVersion` is a value object (three counters) so `DataChanged` stays SQLite-free.

## Domain errors: `CatalogError`

`GraphNotFound { name, existing }`, `NoCatalog { name }`, `GraphAlreadyExists`, `DuplicateElementTable { kind, name }`, `DuplicateLabel`, `DuplicateProperty`, `TableNotFound`, `ColumnNotFound { column, table, available }`, `EndpointNotVertexTable`, `KeyInference { .. }` (missing or ambiguous), `KeyArity`, `WithoutRowid`, `Definition(String)` (other rule violations), `Storage(String)` (repository failure, opaque). `Display` keeps the current messages word for word.

## Application use cases (in the host's application layer)

`CatalogService` with `create_graph(ddl)`, `drop_graph(name, if_exists)`, `execute_ddl(ddl)`, `describe(name)`, `list()`. Each loads/saves through the repository and publishes the matching event after a successful commit.

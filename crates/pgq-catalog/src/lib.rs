//! # pgq-catalog: the Graph Catalog bounded context
//!
//! What a property graph is ([`PropertyGraph`] aggregate), which graph
//! definitions are valid ([`GraphDefinitionService`]), and the ports through
//! which the host stores graphs ([`GraphCatalogRepository`]), reads the
//! database schema ([`SchemaIntrospector`]) and announces changes
//! ([`EventPublisher`], [`DomainEvent`]).
//!
//! This crate is pure Rust and must not depend on SQLite (enforced by
//! `crates/arch-tests`). See `docs/ddd/contexts/graph-catalog.md`.

pub mod definition;
pub mod error;
pub mod events;
pub mod memory;
pub mod model;
pub mod names;
pub mod repository;
pub mod schema;

pub use definition::GraphDefinitionService;
pub use error::{CatalogError, ElementKind};
pub use events::{
    DataVersion, DomainEvent, EventBus, EventPublisher, EventSubscriber, NoopPublisher, RecordingPublisher,
};
pub use memory::InMemoryGraphCatalogRepository;
pub use model::{
    Discriminator, EdgeTable, EdgeTableId, Endpoint, Graph, Property, PropertyGraph, VertexTable, VertexTableId,
};
pub use names::{ColumnName, ElementName, GraphName, Label, PropertyName, SchemaName, TableName};
pub use repository::{GraphCatalogRepository, GraphSummary};
pub use schema::{ColumnSchema, ForeignKeyColumn, SchemaIntrospector, TableSchema};

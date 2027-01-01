//! Domain events and a synchronous in-process event bus.
//!
//! Catalog changes (`Graph*`) are published by the catalog use cases after a
//! successful commit; `DataChanged` is published by the host when it observes
//! a new [`DataVersion`]. Caches subscribe and invalidate themselves.

use crate::names::GraphName;
use std::cell::RefCell;

/// Version counters of a database connection: local changes, changes by other
/// connections, schema changes. Any difference means cached derived data
/// (CSR adjacency, plans) may be stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct DataVersion {
    pub total_changes: i64,
    pub data_version: i64,
    pub schema_version: i64,
    /// Fingerprint of the data and schema versions of all databases other than
    /// `main` (attached files, `temp`); graphs may use tables in them.
    pub attached: u64,
}

impl DataVersion {
    pub fn schema_changed_since(&self, older: &DataVersion) -> bool {
        self.schema_version != older.schema_version
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainEvent {
    GraphCreated { graph: GraphName },
    GraphReplaced { graph: GraphName },
    GraphDropped { graph: GraphName },
    DataChanged { from: Option<DataVersion>, to: DataVersion },
}

impl DomainEvent {
    /// The graph a catalog event is about (`None` for data changes).
    pub fn graph(&self) -> Option<&GraphName> {
        match self {
            DomainEvent::GraphCreated { graph }
            | DomainEvent::GraphReplaced { graph }
            | DomainEvent::GraphDropped { graph } => Some(graph),
            DomainEvent::DataChanged { .. } => None,
        }
    }
}

/// Outgoing port for domain events.
pub trait EventPublisher {
    fn publish(&self, event: &DomainEvent);
}

/// Something that reacts to domain events (e.g. a cache invalidator).
/// Handlers must be idempotent and must not fail.
pub trait EventSubscriber {
    fn on_event(&self, event: &DomainEvent);
}

impl<F: Fn(&DomainEvent)> EventSubscriber for F {
    fn on_event(&self, event: &DomainEvent) {
        self(event)
    }
}

/// Synchronous bus: `publish` delivers to every subscriber in registration order.
#[derive(Default)]
pub struct EventBus {
    subscribers: Vec<Box<dyn EventSubscriber>>,
}

impl EventBus {
    pub fn new() -> Self {
        EventBus::default()
    }
    pub fn subscribe(&mut self, s: impl EventSubscriber + 'static) -> &mut Self {
        self.subscribers.push(Box::new(s));
        self
    }
    pub fn with(mut self, s: impl EventSubscriber + 'static) -> Self {
        self.subscribe(s);
        self
    }
    pub fn len(&self) -> usize {
        self.subscribers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.subscribers.is_empty()
    }
}

impl EventPublisher for EventBus {
    fn publish(&self, event: &DomainEvent) {
        for s in &self.subscribers {
            s.on_event(event);
        }
    }
}

/// Publisher that drops every event.
pub struct NoopPublisher;
impl EventPublisher for NoopPublisher {
    fn publish(&self, _: &DomainEvent) {}
}

/// Publisher that records events (for tests).
#[derive(Default)]
pub struct RecordingPublisher {
    pub events: RefCell<Vec<DomainEvent>>,
}
impl EventPublisher for RecordingPublisher {
    fn publish(&self, event: &DomainEvent) {
        self.events.borrow_mut().push(event.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn bus_delivers_in_order() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (a, b) = (log.clone(), log.clone());
        let bus = EventBus::new()
            .with(move |e: &DomainEvent| a.borrow_mut().push(format!("a:{:?}", e.graph().map(|g| g.to_string()))))
            .with(move |_: &DomainEvent| b.borrow_mut().push("b".to_string()));
        bus.publish(&DomainEvent::GraphDropped { graph: "g".into() });
        assert_eq!(*log.borrow(), vec!["a:Some(\"g\")".to_string(), "b".to_string()]);
    }
}

//! Event wiring for one connection: cache invalidators subscribed to the
//! catalog's domain events.

use super::conn_state::ConnState;
use pgq_catalog::{DomainEvent, EventBus, EventSubscriber};
use std::sync::Arc;

/// Invalidates the connection's plan cache and CSR cache.
///
/// - `Graph*`: drop the plans of that graph (and plans that resolve the graph
///   from the query text), and all CSRs of the connection.
/// - `DataChanged`: drop all CSRs; plans only if the schema changed.
pub struct ConnStateInvalidator(pub Arc<ConnState>);

impl EventSubscriber for ConnStateInvalidator {
    fn on_event(&self, e: &DomainEvent) {
        let st = &self.0;
        match e {
            DomainEvent::GraphCreated { graph }
            | DomainEvent::GraphReplaced { graph }
            | DomainEvent::GraphDropped { graph } => {
                st.invalidate(Some(graph.as_str()));
                st.csr.lock().unwrap_or_else(|p| p.into_inner()).clear();
            }
            DomainEvent::DataChanged { from, to } => {
                st.csr.lock().unwrap_or_else(|p| p.into_inner()).clear();
                if from.is_none_or(|f| to.schema_changed_since(&f)) {
                    st.invalidate(None);
                }
            }
        }
    }
}

/// The event bus of a connection.
pub fn host_event_bus(st: &Arc<ConnState>) -> EventBus {
    EventBus::new().with(ConnStateInvalidator(st.clone()))
}

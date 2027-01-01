//! In-memory [`GraphCatalogRepository`] for tests and tools.

use crate::error::CatalogError;
use crate::model::PropertyGraph;
use crate::names::GraphName;
use crate::repository::{GraphCatalogRepository, GraphSummary};
use std::cell::RefCell;

#[derive(Default)]
pub struct InMemoryGraphCatalogRepository {
    graphs: RefCell<Vec<(PropertyGraph, String)>>,
}

impl InMemoryGraphCatalogRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

impl GraphCatalogRepository for InMemoryGraphCatalogRepository {
    fn exists(&self, name: &GraphName) -> Result<bool, CatalogError> {
        Ok(self.graphs.borrow().iter().any(|(g, _)| g.name == *name))
    }
    fn load(&self, name: &GraphName) -> Result<PropertyGraph, CatalogError> {
        let gs = self.graphs.borrow();
        if gs.is_empty() {
            return Err(CatalogError::NoCatalog { name: name.to_string() });
        }
        gs.iter().find(|(g, _)| g.name == *name).map(|(g, _)| g.clone()).ok_or_else(|| {
            let mut existing: Vec<GraphName> = gs.iter().map(|(g, _)| g.name.clone()).collect();
            existing.sort();
            CatalogError::GraphNotFound {
                name: name.to_string(),
                existing: existing.into_iter().map(String::from).collect(),
            }
        })
    }
    fn save(&self, graph: &PropertyGraph, ddl: &str, replace: bool) -> Result<(), CatalogError> {
        let mut gs = self.graphs.borrow_mut();
        if let Some(i) = gs.iter().position(|(g, _)| g.name == graph.name) {
            if !replace {
                return Err(CatalogError::GraphAlreadyExists { name: graph.name.to_string() });
            }
            gs.remove(i);
        }
        gs.push((graph.clone(), ddl.trim().to_string()));
        Ok(())
    }
    fn delete(&self, name: &GraphName) -> Result<bool, CatalogError> {
        let mut gs = self.graphs.borrow_mut();
        let n = gs.len();
        gs.retain(|(g, _)| g.name != *name);
        Ok(gs.len() != n)
    }
    fn list(&self) -> Result<Vec<GraphSummary>, CatalogError> {
        let mut out: Vec<GraphSummary> = self
            .graphs
            .borrow()
            .iter()
            .map(|(g, ddl)| {
                let mut vl: Vec<_> = g.vertices.iter().map(|v| v.label.clone()).collect();
                let mut sl: Vec<_> =
                    g.vertices.iter().flat_map(|v| v.discriminator.iter().flat_map(|d| d.sub_labels.clone())).collect();
                let mut el: Vec<_> = g.edges.iter().map(|e| e.label.clone()).collect();
                vl.sort();
                sl.sort();
                el.sort();
                GraphSummary {
                    name: g.name.clone(),
                    vertex_tables: g.vertices.iter().map(|v| v.name.clone()).collect(),
                    edge_tables: g.edges.iter().map(|e| e.name.clone()).collect(),
                    labels: vl.into_iter().chain(sl).chain(el).collect(),
                    ddl: ddl.clone(),
                    created_at: String::new(),
                }
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
}

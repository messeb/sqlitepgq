//! Catalog use cases: define, replace, drop, describe and list property graphs.
//! Publishes `GraphCreated` / `GraphReplaced` / `GraphDropped` after each
//! successful change.

use super::AppError;
use pgq_catalog::{
    CatalogError, DomainEvent, EventPublisher, GraphCatalogRepository, GraphDefinitionService, GraphName, GraphSummary,
    PropertyGraph, SchemaIntrospector,
};
use pgq_parser::{CreateGraph, Statement};

pub struct CatalogService<'a> {
    repo: &'a dyn GraphCatalogRepository,
    schema: &'a dyn SchemaIntrospector,
    events: &'a dyn EventPublisher,
}

impl<'a> CatalogService<'a> {
    pub fn new(
        repo: &'a dyn GraphCatalogRepository,
        schema: &'a dyn SchemaIntrospector,
        events: &'a dyn EventPublisher,
    ) -> Self {
        CatalogService { repo, schema, events }
    }

    /// Execute `CREATE PROPERTY GRAPH` / `DROP PROPERTY GRAPH` text. Returns a status message.
    pub fn execute_ddl(&self, ddl: &str) -> Result<String, AppError> {
        match pgq_parser::parse_statement(ddl)? {
            Statement::CreateGraph(c) => self.create_graph(&c, ddl),
            Statement::DropGraph { name, if_exists } => self.drop_graph(&name, if_exists),
        }
    }

    pub fn create_graph(&self, c: &CreateGraph, ddl: &str) -> Result<String, AppError> {
        let name = GraphName::new(c.name.as_str());
        let exists = self.repo.exists(&name)?;
        if exists && c.if_not_exists {
            return Ok(format!("property graph {} already exists", c.name));
        }
        if exists && !c.or_replace {
            return Err(CatalogError::GraphAlreadyExists { name: c.name.clone() }.into());
        }
        let g = self.define(c)?;
        self.repo.save(&g, ddl, exists)?;
        self.events.publish(&if exists {
            DomainEvent::GraphReplaced { graph: g.name.clone() }
        } else {
            DomainEvent::GraphCreated { graph: g.name.clone() }
        });
        Ok(format!("created property graph {}", g.name))
    }

    /// Validate a definition against the schema without storing it.
    pub fn define(&self, c: &CreateGraph) -> Result<PropertyGraph, AppError> {
        Ok(GraphDefinitionService::new(self.schema).define(c)?)
    }

    pub fn drop_graph(&self, name: &str, if_exists: bool) -> Result<String, AppError> {
        let gname = GraphName::new(name);
        if !self.repo.delete(&gname)? {
            if if_exists {
                return Ok(format!("property graph {name} does not exist"));
            }
            return Err(CatalogError::GraphNotFound { name: name.to_string(), existing: Vec::new() }.into());
        }
        self.events.publish(&DomainEvent::GraphDropped { graph: gname });
        Ok(format!("dropped property graph {name}"))
    }

    pub fn describe(&self, name: &str) -> Result<PropertyGraph, AppError> {
        Ok(self.repo.load(&GraphName::new(name))?)
    }

    pub fn list(&self) -> Result<Vec<GraphSummary>, AppError> {
        Ok(self.repo.list()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgq_catalog::*;

    struct OneTable;
    impl SchemaIntrospector for OneTable {
        fn table(&self, _: Option<&SchemaName>, t: &str) -> Result<TableSchema, CatalogError> {
            if !t.eq_ignore_ascii_case("person") {
                return Err(CatalogError::TableNotFound { table: t.into() });
            }
            Ok(TableSchema {
                name: "person".into(),
                columns: vec![ColumnSchema { name: "id".into(), decl_type: "INTEGER".into(), pk: 1 }],
                without_rowid: false,
            })
        }
        fn foreign_keys(&self, _: Option<&SchemaName>, _: &TableName) -> Result<Vec<ForeignKeyColumn>, CatalogError> {
            Ok(vec![])
        }
        fn first_dangling_key(
            &self,
            _: &PropertyGraph,
            _: usize,
            _: Endpoint<'_>,
        ) -> Result<Option<String>, CatalogError> {
            Ok(None)
        }
    }

    #[test]
    fn lifecycle_publishes_events() {
        let repo = InMemoryGraphCatalogRepository::new();
        let ev = RecordingPublisher::default();
        let s = CatalogService::new(&repo, &OneTable, &ev);
        let ddl = "CREATE PROPERTY GRAPH g VERTEX TABLES (person)";
        assert_eq!(s.execute_ddl(ddl).unwrap(), "created property graph g");
        assert_eq!(s.execute_ddl(ddl).unwrap_err().to_string(), "property graph g already exists");
        assert_eq!(
            s.execute_ddl("CREATE PROPERTY GRAPH IF NOT EXISTS g VERTEX TABLES (person)").unwrap(),
            "property graph g already exists"
        );
        s.execute_ddl("CREATE OR REPLACE PROPERTY GRAPH g VERTEX TABLES (person)").unwrap();
        assert_eq!(s.drop_graph("G", false).unwrap(), "dropped property graph G");
        assert_eq!(s.drop_graph("g", false).unwrap_err().to_string(), "property graph g does not exist");
        assert_eq!(s.drop_graph("g", true).unwrap(), "property graph g does not exist");
        assert!(s.execute_ddl("CREATE PROPERTY GRAPH h VERTEX TABLES (nope)").is_err());
        let g = GraphName::from("g");
        assert_eq!(
            *ev.events.borrow(),
            vec![
                DomainEvent::GraphCreated { graph: g.clone() },
                DomainEvent::GraphReplaced { graph: g.clone() },
                DomainEvent::GraphDropped { graph: g },
            ]
        );
    }
}

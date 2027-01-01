//! GraphDefinitionService against a fake schema: catalog rules without SQLite.

use pgq_catalog::*;
use std::collections::HashMap;

#[derive(Default)]
struct FakeSchema {
    tables: HashMap<String, TableSchema>,
    fks: HashMap<String, Vec<ForeignKeyColumn>>,
    dangling: Option<String>,
}

impl FakeSchema {
    fn table(mut self, name: &str, cols: &[(&str, &str, u32)]) -> Self {
        let columns =
            cols.iter().map(|(n, t, pk)| ColumnSchema { name: (*n).into(), decl_type: (*t).into(), pk: *pk }).collect();
        self.tables.insert(name.to_lowercase(), TableSchema { name: name.into(), columns, without_rowid: false });
        self
    }
    fn fk(mut self, table: &str, id: i64, to_table: &str, from: &str, to: Option<&str>) -> Self {
        self.fks.entry(table.to_lowercase()).or_default().push(ForeignKeyColumn {
            id,
            table: to_table.into(),
            from: from.into(),
            to: to.map(Into::into),
        });
        self
    }
}

impl SchemaIntrospector for FakeSchema {
    fn table(&self, _: Option<&SchemaName>, table: &str) -> Result<TableSchema, CatalogError> {
        self.tables.get(&table.to_lowercase()).cloned().ok_or(CatalogError::TableNotFound { table: table.into() })
    }
    fn foreign_keys(&self, _: Option<&SchemaName>, table: &TableName) -> Result<Vec<ForeignKeyColumn>, CatalogError> {
        Ok(self.fks.get(&table.to_lowercase()).cloned().unwrap_or_default())
    }
    fn first_dangling_key(&self, _: &PropertyGraph, _: usize, _: Endpoint<'_>) -> Result<Option<String>, CatalogError> {
        Ok(self.dangling.clone())
    }
}

fn social() -> FakeSchema {
    FakeSchema::default()
        .table("Person", &[("id", "INTEGER", 1), ("name", "TEXT", 0)])
        .table("knows", &[("src", "INTEGER", 0), ("dst", "INTEGER", 0), ("w", "REAL", 0)])
}

fn define(schema: &FakeSchema, ddl: &str) -> Result<PropertyGraph, CatalogError> {
    let pgq_parser::Statement::CreateGraph(c) = pgq_parser::parse_statement(ddl).unwrap() else {
        panic!("not a create")
    };
    GraphDefinitionService::new(schema).define(&c)
}

const DDL: &str = "CREATE PROPERTY GRAPH social VERTEX TABLES (person LABEL Person)
  EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id) DESTINATION KEY (dst) REFERENCES person (id) LABEL Knows)";

#[test]
fn resolves_explicit_keys() {
    let g = define(&social(), DDL).unwrap();
    assert_eq!(g.name, "SOCIAL");
    let v = &g.vertices[0];
    assert_eq!(v.table.as_str(), "Person", "canonical table spelling");
    assert!(v.key_is_rowid);
    assert_eq!(v.properties.len(), 2);
    let e = &g.edges[0];
    assert_eq!(e.src, VertexTableId(0));
    assert_eq!(e.src_key, vec![ColumnName::from("src")]);
    assert_eq!(g.vertex(e.dst).label, "person");
}

#[test]
fn infers_keys_from_foreign_keys_and_rejects_ambiguity() {
    let s = social().fk("knows", 0, "person", "src", Some("id"));
    let g = define(
        &s,
        "CREATE PROPERTY GRAPH g VERTEX TABLES (person) EDGE TABLES (knows SOURCE person DESTINATION person)",
    )
    .unwrap();
    assert_eq!(g.edges[0].dst_key[0], "src");
    let s = s.fk("knows", 1, "person", "dst", Some("id"));
    let err = define(
        &s,
        "CREATE PROPERTY GRAPH g VERTEX TABLES (person) EDGE TABLES (knows SOURCE person DESTINATION person)",
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .starts_with("multiple primary key - foreign key relationships detected between knows and Person"),
        "{err}"
    );
}

#[test]
fn rule_violations_have_stable_messages() {
    let s = social();
    let cases = [
        ("CREATE PROPERTY GRAPH g VERTEX TABLES (person, person)", "vertex table person is listed twice; use AS to give it another name"),
        ("CREATE PROPERTY GRAPH g VERTEX TABLES (person LABEL x, knows LABEL X)", "label X is used by more than one element table"),
        ("CREATE PROPERTY GRAPH g VERTEX TABLES (nope)", "table nope does not exist"),
        (
            "CREATE PROPERTY GRAPH g VERTEX TABLES (person PROPERTIES (age))",
            "column age does not exist in table Person (columns: id, name)",
        ),
        (
            "CREATE PROPERTY GRAPH g VERTEX TABLES (person) EDGE TABLES (knows SOURCE KEY (src) REFERENCES other (id) DESTINATION KEY (dst) REFERENCES person (id))",
            "vertex table other is not part of the property graph",
        ),
    ];
    for (ddl, msg) in cases {
        assert_eq!(define(&s, ddl).unwrap_err().to_string(), msg, "{ddl}");
    }
}

#[test]
fn dangling_edges_are_rejected() {
    let s = FakeSchema { dangling: Some("[7]".into()), ..social() };
    let err = define(&s, DDL).unwrap_err().to_string();
    assert!(err.starts_with("incomplete edge: a row of edge table knows has source key (src) = [7]"), "{err}");
}

#[test]
fn in_memory_repository_round_trip() {
    let repo = InMemoryGraphCatalogRepository::new();
    let g = define(&social(), DDL).unwrap();
    assert!(matches!(repo.load(&"social".into()), Err(CatalogError::NoCatalog { .. })));
    repo.save(&g, DDL, false).unwrap();
    assert!(repo.exists(&"Social".into()).unwrap());
    assert_eq!(repo.save(&g, DDL, false).unwrap_err().to_string(), "property graph social already exists");
    assert_eq!(
        repo.load(&"x".into()).unwrap_err().to_string(),
        "property graph x does not exist (existing graphs: social)"
    );
    assert_eq!(repo.list().unwrap()[0].labels, vec![Label::from("Person"), Label::from("Knows")]);
    assert!(repo.delete(&"social".into()).unwrap());
    assert!(!repo.delete(&"social".into()).unwrap());
}

#[test]
fn model_json_matches_persisted_format() {
    let g = define(&social(), DDL).unwrap();
    let j = serde_json::to_value(&g).unwrap();
    assert_eq!(j["edges"][0]["src"], 0);
    assert_eq!(j["vertices"][0]["properties"][0], serde_json::json!({"name": "id", "column": "id"}));
    assert!(j["edges"][0].get("cost").is_none());
    let back: PropertyGraph = serde_json::from_value(j).unwrap();
    assert_eq!(back, g);
}

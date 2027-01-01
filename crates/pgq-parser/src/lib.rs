//! # pgq-parser
//!
//! SQL/PGQ (ISO/IEC 9075-16) front end for SQLitePGQ: parses
//! `CREATE PROPERTY GRAPH` / `DROP PROPERTY GRAPH` DDL and
//! `MATCH ... [WHERE ...] [COLUMNS (...)]` graph-table queries into an AST.
//! No SQLite dependency. Errors carry the byte offset, line and column.

pub mod ast;
pub mod error;
pub mod lexer;
mod parser;

pub use ast::*;
pub use error::ParseError;
pub use lexer::{Tok, TokKind};

/// Parse `CREATE PROPERTY GRAPH ...` or `DROP PROPERTY GRAPH ...`.
pub fn parse_statement(src: &str) -> Result<Statement, ParseError> {
    parser::Parser::new(src)?.statement()
}

/// Parse a graph-table query: `MATCH ... [WHERE ...] [COLUMNS (...)]`,
/// optionally written as `GRAPH_TABLE (graph MATCH ...)`.
pub fn parse_query(src: &str) -> Result<GraphTableQuery, ParseError> {
    parser::Parser::new(src)?.query()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddl_basic() {
        let s = parse_statement(
            "CREATE PROPERTY GRAPH social
               VERTEX TABLES (person LABEL Person)
               EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                                  DESTINATION KEY (dst) REFERENCES person (id)
                                  LABEL Knows)",
        )
        .unwrap();
        let Statement::CreateGraph(g) = s else { panic!() };
        assert_eq!(g.name, "social");
        assert_eq!(g.vertex_tables[0].label.as_deref(), Some("Person"));
        let e = &g.edge_tables[0];
        assert_eq!(e.source.key, Some(vec!["src".into()]));
        assert_eq!(e.destination.ref_cols, Some(vec!["id".into()]));
        assert_eq!(e.label.as_deref(), Some("Knows"));
    }

    #[test]
    fn ddl_properties_and_shorthand() {
        let s = parse_statement(
            "CREATE OR REPLACE PROPERTY GRAPH g VERTEX TABLES (
                University PROPERTIES (id, name AS uni_name) LABEL Uni,
                Person AS p PROPERTIES ARE ALL COLUMNS EXCEPT (secret),
                Thing NO PROPERTIES)
             EDGE TABLES (edge_ab SOURCE a DESTINATION b);",
        )
        .unwrap();
        let Statement::CreateGraph(g) = s else { panic!() };
        assert!(g.or_replace);
        assert_eq!(
            g.vertex_tables[0].properties,
            PropertiesDef::List(vec![("id".into(), "id".into()), ("name".into(), "uni_name".into())])
        );
        assert_eq!(g.vertex_tables[1].alias.as_deref(), Some("p"));
        assert_eq!(g.vertex_tables[1].properties, PropertiesDef::AllExcept(vec!["secret".into()]));
        assert_eq!(g.vertex_tables[2].properties, PropertiesDef::None);
        assert_eq!(g.edge_tables[0].source.key, None);
        assert_eq!(g.edge_tables[0].destination.table, "b");
    }

    #[test]
    fn ddl_errors() {
        let e = parse_statement("CREATE PROPERTY GRAPH g VERTEX TABLES ()").unwrap_err();
        assert!(e.message.contains("vertex table name"), "{e}");
        assert_eq!(e.line, 1);
        let e = parse_statement(
            "CREATE PROPERTY GRAPH g VERTEX TABLES (v) EDGE TABLES (e SOURCE KEY (a) REFERENCES v (x, y) DESTINATION v)",
        )
        .unwrap_err();
        assert!(e.message.contains("1 column(s)"), "{e}");
        let e = parse_statement("DROP PROPERTY GRAPH IF EXISTS g x").unwrap_err();
        assert!(e.message.contains("unexpected"), "{e}");
    }

    #[test]
    fn drop() {
        assert_eq!(
            parse_statement("DROP PROPERTY GRAPH IF EXISTS g").unwrap(),
            Statement::DropGraph { name: "g".into(), if_exists: true }
        );
    }

    #[test]
    fn simple_match() {
        let q =
            parse_query("MATCH (a:Person WHERE a.name = 'Alice')-[k:Knows]->(b:Person) COLUMNS (b.name AS name, a.id)")
                .unwrap();
        assert_eq!(q.patterns.len(), 1);
        let p = &q.patterns[0];
        assert_eq!(p.nodes.len(), 2);
        assert_eq!(p.nodes[0].var.as_deref(), Some("a"));
        assert_eq!(p.nodes[0].labels, Some(vec!["Person".into()]));
        assert_eq!(p.nodes[0].where_.as_ref().unwrap().text, "a.name = 'Alice'");
        assert_eq!(p.edges[0].direction, Direction::Right);
        assert_eq!(p.edges[0].var.as_deref(), Some("k"));
        let cols = q.columns.unwrap();
        match &cols[0] {
            ColumnItem::Expr { expr, alias } => {
                assert_eq!(expr.text, "b.name");
                assert_eq!(alias.as_deref(), Some("name"));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn directions_and_abbreviations() {
        let q = parse_query("MATCH (a)<-[e]-(b)-[f]-(c)<-[g]->(d)->(e2)<-(f2)-(g2)<->(h)").unwrap();
        let dirs: Vec<_> = q.patterns[0].edges.iter().map(|e| e.direction).collect();
        assert_eq!(
            dirs,
            vec![
                Direction::Left,
                Direction::Any,
                Direction::Both,
                Direction::Right,
                Direction::Left,
                Direction::Any,
                Direction::Both
            ]
        );
    }

    #[test]
    fn quantifiers() {
        let q = parse_query(
            "MATCH p = ANY SHORTEST (a)-[k:Knows]->{1,3}(b)-[:K]->*(c)-[]->+(d)-[]-{2}(e)-[]->{,4}(f)-[]->{3,}(g)",
        )
        .unwrap();
        let p = &q.patterns[0];
        assert_eq!(p.var.as_deref(), Some("p"));
        assert_eq!(p.prefix, PathPrefix::AnyShortest);
        let qs: Vec<_> = p.edges.iter().map(|e| e.quantifier.unwrap()).map(|q| (q.min, q.max)).collect();
        assert_eq!(qs, vec![(1, Some(3)), (0, None), (1, None), (2, Some(2)), (0, Some(4)), (3, None)]);
        let e = parse_query("MATCH (a)-[k]->{1.5}(b)").unwrap_err();
        assert!(e.message.contains("unsigned integer, got 1.5"), "{e}");
        let e = parse_query("MATCH (a)-[k]->{3,1}(b)").unwrap_err();
        assert!(e.message.contains("smaller"), "{e}");
    }

    #[test]
    fn wrapped_and_where_columns() {
        let q = parse_query(
            "FROM GRAPH_TABLE (snb MATCH (a IS Person)-[k:Knows]->(b:Person|Org), (b)-[]->(c) WHERE a.x > 1 AND (b.y = 2) COLUMNS (*, b.*, count(*) AS n))",
        )
        .unwrap();
        assert_eq!(q.graph.as_deref(), Some("snb"));
        assert_eq!(q.patterns.len(), 2);
        assert_eq!(q.patterns[0].nodes[1].labels, Some(vec!["Person".into(), "Org".into()]));
        assert_eq!(q.where_.unwrap().text, "a.x > 1 AND (b.y = 2)");
        let cols = q.columns.unwrap();
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0], ColumnItem::Star);
    }

    #[test]
    fn optional_and_params() {
        let q =
            parse_query("MATCH (s:Student WHERE s.id = :sid)-[sa:StudyAt]->?(u:University) COLUMNS (s.name)").unwrap();
        assert!(q.patterns[0].edges[0].optional);
        let w = q.patterns[0].nodes[0].where_.as_ref().unwrap();
        assert!(w.toks.iter().any(|t| t.kind == TokKind::Param && t.text == ":sid"));
    }

    #[test]
    fn error_positions() {
        let e = parse_query("MATCH (a:Person)-[k:Knows]=>(b)").unwrap_err();
        assert_eq!(e.column, 27, "{e}");
        let e = parse_query("MATCH (a\n  WHERE a.x = 'oops)").unwrap_err();
        assert!(e.message.contains("unterminated string"), "{e}");
        assert_eq!(e.line, 2);
        let e = parse_query("MATCH (a) COLUMNS (a.x").unwrap_err();
        assert!(e.message.contains("')'"), "{e}");
        assert!(parse_query("").is_err());
        assert!(parse_query("MATCH").is_err());
    }

    #[test]
    fn json_ops_in_expressions() {
        let q = parse_query("MATCH (a) WHERE a.doc ->> '$.x' = 1 COLUMNS (a.doc -> '$.y' AS y)").unwrap();
        assert!(q.where_.unwrap().toks.iter().any(|t| t.text == "->>"));
    }

    #[test]
    fn never_panics_on_garbage() {
        let inputs = [
            "MATCH (",
            "MATCH ()-",
            "MATCH ()-[",
            "MATCH ()-[]",
            "MATCH ()<",
            "MATCH ()<-",
            "MATCH ()-[]->{",
            "MATCH ()-[]->{1,",
            "MATCH (a WHERE",
            "MATCH (a:",
            "MATCH (a:A|",
            "MATCH (a) COLUMNS (",
            "GRAPH_TABLE (",
            "GRAPH_TABLE (g MATCH (a)",
            "MATCH (a) WHERE ((",
            "\"",
            "`x",
            "/* ",
            "x'",
            "MATCH (a) COLUMNS (a AS)",
            "MATCH p = ",
            "MATCH ANY",
            "MATCH SHORTEST x",
            "MATCH (é:Ü)",
            "MATCH ()-[]->{99999999999}()",
        ];
        for i in inputs {
            let _ = parse_query(i);
            let _ = parse_statement(i);
        }
        // every prefix of a valid query
        let q = "FROM GRAPH_TABLE (g MATCH p = ANY SHORTEST (a:Person WHERE a.name = 'x')-[k:Knows WHERE k.w > 1]->{1,3}(b) WHERE a.id <> b.id COLUMNS (path_length(p) AS l, b.*))";
        for n in 0..q.len() {
            let _ = parse_query(&q[..n]);
        }
        assert!(parse_query(q).is_ok());
    }

    #[test]
    fn cheapest_and_cost() {
        let q = parse_query(
            "MATCH p = ANY CHEAPEST TRAIL PATH (a)-[k:Knows WHERE k.cost > 0 COST k.w * 2]->{1,3}(b) COLUMNS (a.id)",
        )
        .unwrap();
        let p = &q.patterns[0];
        assert_eq!(p.prefix, PathPrefix::AnyCheapest);
        assert_eq!(p.mode, Some(PathMode::Trail));
        assert_eq!(p.edges[0].where_.as_ref().unwrap().text, "k.cost > 0");
        assert_eq!(p.edges[0].cost.as_ref().unwrap().text, "k.w * 2");
        let q = parse_query("MATCH CHEAPEST 3 (a)-[COST w]->+(b) COLUMNS (a.id)").unwrap();
        assert_eq!(q.patterns[0].prefix, PathPrefix::CheapestK(3));
        assert_eq!(q.patterns[0].edges[0].var, None);
        assert_eq!(q.patterns[0].edges[0].cost.as_ref().unwrap().text, "w");
        let q = parse_query("MATCH ALL ACYCLIC (a)-[cost]->+(b) COLUMNS (a.id)").unwrap();
        assert_eq!(q.patterns[0].prefix, PathPrefix::All);
        assert_eq!(q.patterns[0].edges[0].var.as_deref(), Some("cost"));
        let q = parse_query("MATCH ALL CHEAPEST (a)-[e]->+(b) COLUMNS (a.id)").unwrap();
        assert_eq!(q.patterns[0].prefix, PathPrefix::AllCheapest);
        for pre in [
            "ANY SHORTEST PATH",
            "ALL SHORTEST PATHS",
            "ANY 2 PATHS",
            "ALL PATHS",
            "SHORTEST 1 GROUPS PATHS",
            "ANY CHEAPEST PATH",
        ] {
            let q = parse_query(&format!("MATCH p = {pre} (a)-[e]->+(b) COLUMNS (a.id)")).unwrap();
            assert_ne!(q.patterns[0].prefix, PathPrefix::None, "{pre}");
        }
    }
}

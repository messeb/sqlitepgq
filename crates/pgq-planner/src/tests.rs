use super::*;

fn p(n: &str) -> Property {
    Property { name: n.into(), column: n.into() }
}

pub fn school() -> Graph {
    Graph {
        name: "school".into(),
        vertices: vec![
            VertexTable {
                name: "Student".into(),
                table: "Student".into(),
                schema: None,
                label: "Student".into(),
                key: vec!["id".into()],
                key_is_rowid: true,
                properties: vec![p("id"), p("name")],
                discriminator: None,
            },
            VertexTable {
                name: "University".into(),
                table: "University".into(),
                schema: None,
                label: "University".into(),
                key: vec!["id".into()],
                key_is_rowid: false,
                properties: vec![p("id"), p("name")],
                discriminator: None,
            },
        ],
        edges: vec![
            EdgeTable {
                name: "know".into(),
                table: "know".into(),
                schema: None,
                label: "Knows".into(),
                src: VertexTableId(0),
                src_key: vec!["src".into()],
                src_ref: vec!["id".into()],
                dst: VertexTableId(0),
                dst_key: vec!["dst".into()],
                dst_ref: vec!["id".into()],
                properties: vec![p("src"), p("dst"), p("since")],
                cost: None,
            },
            EdgeTable {
                name: "studyAt".into(),
                table: "studyAt".into(),
                schema: None,
                label: "StudyAt".into(),
                src: VertexTableId(0),
                src_key: vec!["student_id".into()],
                src_ref: vec!["id".into()],
                dst: VertexTableId(1),
                dst_key: vec!["university_id".into()],
                dst_ref: vec!["id".into()],
                properties: vec![p("student_id"), p("university_id")],
                cost: None,
            },
        ],
    }
}

fn sql(q: &str) -> String {
    plan_text(&school(), q, &Options::default()).unwrap_or_else(|e| panic!("{q}: {e}")).sql
}

fn plan_err(q: &str) -> String {
    plan_text(&school(), q, &Options::default()).unwrap_err().0
}

#[test]
fn fixed_join() {
    let s = sql("MATCH (a:Student WHERE a.name = 'Ana')-[k:Knows]->(b:Student) COLUMNS (b.name)");
    assert_eq!(
        s,
        "SELECT \"b\".\"name\" AS \"name\"\nFROM \"Student\" AS \"a\",\n     \"know\" AS \"k\",\n     \"Student\" AS \"b\"\nWHERE (\"a\".\"name\" = 'Ana') AND (\"k\".\"src\" = \"a\".\"id\" AND \"k\".\"dst\" = \"b\".\"id\")"
    );
}

#[test]
fn label_inference_and_disjunction() {
    let s = sql("MATCH (a:Student)-[:Knows]->()-[]->(u:University) COLUMNS (u.name)");
    assert!(s.contains("\"studyAt\""), "{s}");
    let s = sql("MATCH (a:Student)-[e:Knows|StudyAt]->(b:Student|University) COLUMNS (b.name)");
    assert_eq!(s.matches("UNION ALL").count(), 1, "{s}");
}

#[test]
fn columns_naming() {
    let pl = plan_text(
        &school(),
        "MATCH (a:Student)-[k:Knows]->(b:Student) COLUMNS (a.id, b.id, a.name || '!' AS x, k)",
        &Options::default(),
    )
    .unwrap();
    let names: Vec<_> = pl.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "id_1", "x", "k"]);
    assert!(pl.columns[3].json);
    let pl = plan_text(&school(), "MATCH (a:Student)-[k:Knows]->(b:Student)", &Options::default()).unwrap();
    let names: Vec<_> = pl.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "name", "id_1", "name_1"]);
}

#[test]
fn quantified_cte_and_csr() {
    let s = sql("MATCH (a:Student WHERE a.name = 'Ana')-[k:Knows]->{1,3}(b:Student) COLUMNS (b.name)");
    assert!(s.contains("WITH RECURSIVE"), "{s}");
    let s = sql("MATCH p = ANY SHORTEST (a:Student)-[k:Knows]->+(b:Student) COLUMNS (b.name, path_length(p) AS len)");
    assert!(s.contains("pgq_bfs("), "{s}");
    assert!(s.contains("\"_q1\".len"), "{s}");
    let o = Options { engine: Engine::Cte, ..Default::default() };
    let s =
        plan_text(&school(), "MATCH p = ANY SHORTEST (a:Student)-[k:Knows]->+(b:Student) COLUMNS (vertices(p))", &o)
            .unwrap()
            .sql;
    assert!(s.contains("NOT EXISTS (SELECT 1 FROM json_each"), "{s}");
}

#[test]
fn two_table_quantified_encoding() {
    let s = sql("MATCH (a:Student)-[s:StudyAt]-{2,2}(b:Student) COLUMNS (a.name, b.name)");
    assert!(s.contains("* 2 + 0"), "{s}");
}

#[test]
fn errors() {
    assert!(plan_err("MATCH (a:Nope) COLUMNS (a.x)").contains("label Nope does not exist"));
    assert!(plan_err("MATCH (a:Student) COLUMNS (a.nope)").contains("never registered"));
    assert!(plan_err("MATCH (a:Student)-[k:Knows]->+(b) COLUMNS (k.since)").contains("quantified edge"));
    assert!(plan_err("MATCH ALL SHORTEST (a:Student)-[k:Knows]->+(b)-[j:Knows]->+(c) COLUMNS (c.id)")
        .contains("at most one quantified"));
    assert!(plan_err("MATCH ANY CHEAPEST (a:Student)-[k:Knows]->+(b) COLUMNS (b.id)").contains("no COST column"));
    assert!(plan_err("MATCH ANY 2 (a:Student)-[k:Knows]->(b) COLUMNS (b.id)").contains("needs a quantified edge"));
    let cte = Options { engine: Engine::Cte, ..Options::default() };
    let e = plan_text(&school(), "MATCH ALL SHORTEST (a:Student)-[k:Knows]->+(b) COLUMNS (b.id)", &cte).unwrap_err().0;
    assert!(e.contains("needs the CSR engine"), "{e}");
    assert!(plan_err("MATCH (a:Student)-[k:Knows]->(b), (b)-[k:Knows]->(c) COLUMNS (b.id)").contains("more than once"));
    assert!(plan_err("MATCH (a:Student) COLUMNS (path_length(a))").contains("path variable"));
}

#[test]
fn optional_edge() {
    let s = sql("MATCH (s:Student)-[sa:StudyAt]->?(u:University) COLUMNS (s.name AS student, u.name AS university)");
    assert!(s.contains("LEFT JOIN (\"studyAt\" AS \"sa\" JOIN \"University\" AS \"u\""), "{s}");
}

#[test]
fn between_not_split() {
    let c = split_conjuncts(&pgq_parser::lexer::tokenize("a.x BETWEEN 1 AND 3 AND b.y = 2").unwrap());
    assert_eq!(c.len(), 2);
}

#[test]
fn path_selectors_and_modes() {
    let cte = Options { engine: Engine::Cte, ..Options::default() };
    let q = |t: &str| plan_text(&school(), t, &cte).unwrap_or_else(|e| panic!("{t}: {e}")).sql;
    let s = q("MATCH p = ALL SHORTEST TRAIL (a:Student)-[k:Knows]->+(b) COLUMNS (vertices(p) AS v)");
    assert!(s.contains("rank() OVER (PARTITION BY s, n ORDER BY len)"), "{s}");
    assert!(s.contains("json_each(r.ep)"), "{s}");
    let s = q("MATCH p = CHEAPEST 2 (a:Student)-[k:Knows COST k.since]->{1,3}(b) COLUMNS (path_cost(p) AS c)");
    assert!(s.contains("pgq_check_cost(\"k\".\"since\") AS w"), "{s}");
    assert!(s.contains("_rk <= 2"), "{s}");
    let s = q("MATCH ACYCLIC (a:Student)-[k:Knows]->(b)-[j:Knows]->(c) COLUMNS (c.id)");
    assert!(s.contains("\"a\".rowid IS NOT \"c\".rowid"), "{s}");
    let s = sql("MATCH ANY SHORTEST SIMPLE (a:Student)-[k:Knows]->+(b) COLUMNS (b.id)");
    assert!(s.contains("pgq_paths(") && s.contains("'simple', 'any_shortest'"), "{s}");
}

#[test]
fn keyspace_reach_skips_destination_join() {
    let csr = Options { engine: Engine::Csr, ..Options::default() };
    let q = |t: &str, o: &Options| plan_text(&school(), t, o).unwrap_or_else(|e| panic!("{t}: {e}")).sql;
    // destination used only by its rowid key: no join back to Student
    let s = q("MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student WHERE b.id = 7) COLUMNS (b.id AS id, element_id(b) AS e)", &csr);
    assert!(!s.contains("\"Student\" AS \"b\""), "{s}");
    assert!(s.contains("\"_q1\".d AS \"id\""), "{s}");
    assert!(s.contains("(\"_q1\".d = 7)"), "{s}");
    assert!(s.contains("-- pgq:targets SELECT rowid FROM \"Student\"'"), "{s}");
    // backward step filters the arriving side (src)
    let s = q("MATCH (a:Student WHERE a.id = 1)<-[k:Knows]-{1,2}(b:Student) COLUMNS (b.id AS id)", &csr);
    assert!(
        s.contains("\"k\".\"dst\" AS f, \"k\".\"src\" AS t")
            && s.contains("-- pgq:targets SELECT rowid FROM \"Student\"")
            && !s.contains("AS \"b\""),
        "{s}"
    );
    // a non-key property (in COLUMNS or in the element WHERE) keeps the join
    for t in [
        "MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student) COLUMNS (b.name AS n)",
        "MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student WHERE b.name = 'x') COLUMNS (b.id AS id)",
        "MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student) COLUMNS (b.id AS id, b.name AS n)",
    ] {
        let s = q(t, &csr);
        assert!(s.contains("\"Student\" AS \"b\"") && !s.contains("pgq:targets"), "{t}: {s}");
    }
    // b reused elsewhere, or a non-rowid key, or the CTE engine: unchanged
    let s =
        q("MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student)-[s:StudyAt]->(u) COLUMNS (b.id AS id)", &csr);
    assert!(s.contains("\"Student\" AS \"b\""), "{s}");
    let cte = Options { engine: Engine::Cte, ..Options::default() };
    let s = q("MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student) COLUMNS (b.id AS id)", &cte);
    assert!(s.contains("\"Student\" AS \"b\""), "{s}");
    let off = Options { keyspace: false, ..csr.clone() };
    let s = q("MATCH (a:Student WHERE a.id = 1)-[k:Knows]->{1,4}(b:Student) COLUMNS (b.id AS id)", &off);
    assert!(s.contains("\"Student\" AS \"b\""), "{s}");
}

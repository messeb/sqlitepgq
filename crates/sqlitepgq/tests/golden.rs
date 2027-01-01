//! Golden end-to-end tests: load the built extension into the sqlite3 CLI
//! (Homebrew sqlite or `$SQLITE3_BIN`; macOS /usr/bin/sqlite3 cannot load
//! extensions) and compare query output.
//!
//! Without a capable sqlite3 binary the tests are skipped with a message. They
//! fail instead if `CI` or `SQLITE3_BIN` is set, so a run cannot pass untested.

use std::path::{Path, PathBuf};
use std::process::Command;

const SETUP: &str = r#"
CREATE TABLE Person (id INTEGER PRIMARY KEY, name TEXT, age INTEGER);
CREATE TABLE City (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE knows (src INTEGER REFERENCES Person(id), dst INTEGER REFERENCES Person(id), w INTEGER);
CREATE TABLE lives (pid INTEGER, cid INTEGER);
INSERT INTO Person VALUES (1,'a',30),(2,'b',40),(3,'c',50),(4,'d',60),(5,'e',70);
INSERT INTO City VALUES (10,'X'),(11,'Y');
INSERT INTO knows VALUES (1,2,1),(2,3,2),(3,1,3),(3,4,4);
INSERT INTO lives VALUES (1,10),(2,10),(4,11);
SELECT pgq_create_graph('CREATE PROPERTY GRAPH g
  VERTEX TABLES (Person, City)
  EDGE TABLES (
    knows SOURCE KEY (src) REFERENCES Person (id) DESTINATION KEY (dst) REFERENCES Person (id) LABEL Knows,
    lives SOURCE KEY (pid) REFERENCES Person (id) DESTINATION KEY (cid) REFERENCES City (id) LABEL LivesIn
  )') IS NOT NULL;
"#;

fn sqlite_bin() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    let explicit = std::env::var("SQLITE3_BIN").ok();
    let required = explicit.is_some() || std::env::var_os("CI").is_some();
    if let Some(p) = explicit {
        cands.push(p.into());
    } else {
        cands.push("/opt/homebrew/opt/sqlite/bin/sqlite3".into());
        cands.push("/usr/local/opt/sqlite/bin/sqlite3".into());
        if !cfg!(target_os = "macos") {
            cands.push("sqlite3".into());
        }
    }
    let bin = cands
        .into_iter()
        .find(|p| Command::new(p).arg("-version").output().map(|o| o.status.success()).unwrap_or(false));
    assert!(bin.is_some() || !required, "no working sqlite3 binary found (SQLITE3_BIN or CI is set)");
    bin
}

fn ext_path() -> PathBuf {
    // `cargo test` builds only the rlib for integration tests, so build the
    // cdylib explicitly (once per test binary) to avoid loading a stale one.
    static BUILT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    // CARGO_TARGET_TMPDIR is <target>/tmp. The location of the test binary itself
    // depends on the Cargo version, so do not derive the path from it.
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap().join(profile);
    BUILT.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut cmd = Command::new(cargo);
        cmd.args(["build", "-p", "sqlitepgq", "--lib"]);
        if profile == "release" {
            cmd.arg("--release");
        }
        let st = cmd.status().expect("failed to run cargo build");
        assert!(st.success(), "cargo build -p sqlitepgq failed");
    });
    dir.join("libsqlitepgq")
}

/// Run `sql` after loading the extension and SETUP; returns stdout (list mode, `|` separator)
/// or `ERR: <stderr>`.
fn run(sql: &str) -> Option<String> {
    let bin = match sqlite_bin() {
        Some(b) => b,
        None => {
            eprintln!("skipping: no sqlite3 binary able to load extensions (set SQLITE3_BIN)");
            return None;
        }
    };
    let script = format!(".load {}\n{SETUP}\n{sql}\n", ext_path().display());
    let out = Command::new(bin)
        .args(["-batch", "-bail", ":memory:"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(script.as_bytes())?;
            c.wait_with_output()
        })
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    // first line is the "1" from SETUP's create
    let body: Vec<&str> = stdout.lines().skip(1).collect();
    if !out.status.success() {
        return Some(format!("ERR: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Some(body.join("\n"))
}

/// Rows of `graph_table_json('g', q)` sorted, joined with newlines.
fn gj(q: &str) -> Option<String> {
    run(&format!("SELECT value FROM graph_table_json('g', '{}') ORDER BY value;", q.replace('\'', "''")))
}

fn gj_engine(q: &str, engine: &str) -> Option<String> {
    run(&format!(
        "SELECT pgq_engine('{engine}') IS NULL;\nSELECT value FROM graph_table_json('g', '{}') ORDER BY value;",
        q.replace('\'', "''")
    ))
    .map(|s| s.lines().skip(1).collect::<Vec<_>>().join("\n"))
}

macro_rules! golden {
    ($name:ident, $q:expr, $expected:expr) => {
        #[test]
        fn $name() {
            if let Some(got) = gj($q) {
                assert_eq!(got.trim(), $expected.trim(), "query: {}", $q);
            }
        }
    };
}

macro_rules! golden_both {
    ($name:ident, $q:expr, $expected:expr) => {
        #[test]
        fn $name() {
            for e in ["cte", "csr"] {
                if let Some(got) = gj_engine($q, e) {
                    assert_eq!(got.trim(), $expected.trim(), "engine {e}, query: {}", $q);
                }
            }
        }
    };
}

// ---------------------------------------------------------------- basics

#[test]
fn version() {
    if let Some(v) = run("SELECT pgq_version();") {
        assert_eq!(v.trim(), env!("CARGO_PKG_VERSION"));
    }
}

#[test]
fn graphs_listing() {
    if let Some(v) = run("SELECT name, vertex_tables, edge_tables, labels FROM pgq_graphs;") {
        assert_eq!(v.trim(), r#"g|["Person","City"]|["knows","lives"]|["City","Person","Knows","LivesIn"]"#);
    }
}

#[test]
fn drop_graph() {
    if let Some(v) = run("SELECT pgq_drop_graph('g'); SELECT count(*) FROM pgq_graphs;") {
        assert!(v.trim().ends_with('0'), "{v}");
    }
}

#[test]
fn drop_graph_ddl() {
    if let Some(v) = run("SELECT pgq_create_graph('DROP PROPERTY GRAPH g'); SELECT count(*) FROM pgq_graphs;") {
        assert!(v.trim().ends_with('0'), "{v}");
    }
}

#[test]
fn create_duplicate_fails() {
    if let Some(v) = run("SELECT pgq_create_graph('CREATE PROPERTY GRAPH g VERTEX TABLES (Person)');") {
        assert!(v.starts_with("ERR"), "{v}");
    }
}

#[test]
fn create_or_replace() {
    if let Some(v) =
        run("SELECT pgq_create_graph('CREATE OR REPLACE PROPERTY GRAPH g VERTEX TABLES (Person)') IS NOT NULL; SELECT vertex_tables, edge_tables FROM pgq_graphs;")
    {
        assert_eq!(v.trim(), "1\n[\"Person\"]|[]");
    }
}

#[test]
fn unknown_table_fails() {
    if let Some(v) = run("SELECT pgq_create_graph('CREATE PROPERTY GRAPH h VERTEX TABLES (Nope)');") {
        assert!(v.starts_with("ERR") && v.contains("Nope"), "{v}");
    }
}

#[test]
fn parse_error_reports_position() {
    if let Some(v) = gj("MATCH (a:Person-[k:Knows]->(b) COLUMNS (a.id)") {
        assert!(v.starts_with("ERR") && v.contains("line"), "{v}");
    }
}

#[test]
fn unknown_label_fails() {
    if let Some(v) = gj("MATCH (a:Nope) COLUMNS (a.id)") {
        assert!(v.starts_with("ERR") && v.contains("Nope"), "{v}");
    }
}

#[test]
fn to_sql_returns_sql() {
    if let Some(v) =
        run("SELECT pgq_to_sql('g', 'MATCH (a:Person)-[k:Knows]->(b:Person) COLUMNS (a.id)') LIKE 'SELECT%';")
    {
        assert_eq!(v.trim(), "1");
    }
}

#[test]
fn describe_graph_json() {
    if let Some(v) = run("SELECT json_array_length(pgq_describe_graph('g'), '$.vertices');") {
        assert_eq!(v.trim(), "2");
    }
}

// ---------------------------------------------------------------- fixed patterns

golden!(
    vertex_scan,
    "MATCH (p:Person) WHERE p.age >= 50 COLUMNS (p.name)",
    r#"{"name":"c"}
{"name":"d"}
{"name":"e"}"#
);

golden!(
    one_hop,
    "MATCH (a:Person)-[k:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b)",
    r#"{"a":"a","b":"b"}
{"a":"b","b":"c"}
{"a":"c","b":"a"}
{"a":"c","b":"d"}"#
);

golden!(one_hop_left, "MATCH (a:Person WHERE a.name = 'a')<-[k:Knows]-(b:Person) COLUMNS (b.name)", r#"{"name":"c"}"#);

golden!(
    one_hop_undirected,
    "MATCH (a:Person WHERE a.name = 'a')-[k:Knows]-(b:Person) COLUMNS (b.name)",
    r#"{"name":"b"}
{"name":"c"}"#
);

golden!(
    edge_props,
    "MATCH (a:Person)-[k:Knows WHERE k.w > 2]->(b:Person) COLUMNS (a.name AS a, k.w, b.name AS b)",
    r#"{"a":"c","w":3,"b":"a"}
{"a":"c","w":4,"b":"d"}"#
);

golden!(
    two_hop,
    "MATCH (a:Person)-[:Knows]->(m:Person)-[:Knows]->(b:Person) WHERE a.name = 'a' COLUMNS (m.name AS m, b.name AS b)",
    r#"{"m":"b","b":"c"}"#
);

golden!(triangle, "MATCH (a:Person)-[:Knows]->(b:Person)-[:Knows]->(c:Person)-[:Knows]->(a) WHERE a.id = 1 COLUMNS (b.name AS b, c.name AS c)", r#"{"b":"b","c":"c"}"#);

golden!(
    cross_table,
    "MATCH (p:Person)-[:LivesIn]->(c:City) COLUMNS (p.name AS p, c.name AS c)",
    r#"{"p":"a","c":"X"}
{"p":"b","c":"X"}
{"p":"d","c":"Y"}"#
);

golden!(
    label_disjunction,
    "MATCH (a:Person WHERE a.id = 1)-[e:Knows|LivesIn]->(b:Person|City) COLUMNS (b.name)",
    r#"{"name":"X"}
{"name":"b"}"#
);

golden!(
    anonymous_vertex_inferred,
    "MATCH (a:Person WHERE a.id = 4)-[:LivesIn]->(c) COLUMNS (c.name)",
    r#"{"name":"Y"}"#
);

golden!(
    optional_edge,
    "MATCH (p:Person)-[:LivesIn]->?(c:City) COLUMNS (p.name AS p, c.name AS c)",
    r#"{"p":"a","c":"X"}
{"p":"b","c":"X"}
{"p":"c","c":null}
{"p":"d","c":"Y"}
{"p":"e","c":null}"#
);

golden!(
    column_expression,
    "MATCH (p:Person WHERE p.id = 2) COLUMNS (p.age * 2 AS twice, upper(p.name) AS n)",
    r#"{"twice":80,"n":"B"}"#
);

golden!(default_columns, "MATCH (p:Person WHERE p.id = 5)", r#"{"id":5,"name":"e","age":70}"#);

golden!(
    element_id_vertex,
    "MATCH (p:Person WHERE p.id = 3) COLUMNS (element_id(p) AS e)",
    r#"{"e":{"label":"Person","rowid":3}}"#
);

// ---------------------------------------------------------------- quantifiers

golden_both!(exact_two, "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{2}(b:Person) COLUMNS (b.name)", r#"{"name":"c"}"#);

golden_both!(
    range_1_3,
    "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{1,3}(b:Person) COLUMNS (b.name)",
    r#"{"name":"a"}
{"name":"b"}
{"name":"c"}
{"name":"d"}"#
);

golden_both!(
    star_includes_self,
    "MATCH (a:Person WHERE a.id = 5)-[:Knows]->*(b:Person) COLUMNS (b.name)",
    r#"{"name":"e"}"#
);

golden_both!(
    plus_unbounded,
    "MATCH (a:Person WHERE a.id = 4)<-[:Knows]-+(b:Person) COLUMNS (b.name)",
    r#"{"name":"a"}
{"name":"b"}
{"name":"c"}"#
);

golden_both!(
    shortest_len,
    "MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person) COLUMNS (b.name, path_length(p) AS len)",
    r#"{"name":"a","len":3}
{"name":"b","len":1}
{"name":"c","len":2}
{"name":"d","len":3}"#
);

golden_both!(shortest_vertices, "MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person WHERE b.id = 4) COLUMNS (vertices(p) AS v, path_length(p) AS len)", r#"{"v":[1,2,3,4],"len":3}"#);

golden_both!(
    shortest_edges,
    "MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->+(b:Person WHERE b.id = 4) COLUMNS (edges(p) AS e)",
    r#"{"e":[1,2,4]}"#
);

golden_both!(shortest_min_bound, "MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->{2,3}(b:Person) COLUMNS (b.name, path_length(p) AS len)", r#"{"name":"a","len":3}
{"name":"c","len":2}
{"name":"d","len":3}"#);

golden_both!(
    zero_zero,
    "MATCH (a:Person WHERE a.id = 2)-[:Knows]->{0,0}(b:Person) COLUMNS (b.name)",
    r#"{"name":"b"}"#
);

golden_both!(
    quantified_undirected,
    "MATCH (a:Person WHERE a.id = 4)-[:Knows]-{1,2}(b:Person) COLUMNS (b.name)",
    r#"{"name":"a"}
{"name":"b"}
{"name":"c"}
{"name":"d"}"#
);

golden_both!(
    quantified_edge_filter,
    "MATCH (a:Person WHERE a.id = 1)-[k:Knows WHERE k.w < 4]->+(b:Person) COLUMNS (b.name)",
    r#"{"name":"a"}
{"name":"b"}
{"name":"c"}"#
);

golden_both!(
    quantified_then_fixed,
    "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{1,2}(b:Person)-[:LivesIn]->(c:City) COLUMNS (b.name AS b, c.name AS c)",
    r#"{"b":"b","c":"X"}"#
);

#[test]
fn pgq_bfs_direct() {
    if let Some(v) = run(
        "SELECT d, len, vertices, edges FROM pgq_bfs('SELECT src, dst, rowid FROM knows', 1, 1, -1, 1, 1) ORDER BY d;",
    ) {
        assert_eq!(v.trim(), "1|3|[2,3,1]|[1,2,3]\n2|1|[2]|[1]\n3|2|[2,3]|[1,2]\n4|3|[2,3,4]|[1,2,4]");
    }
}

#[test]
fn pgq_bfs_ordinal_edge_ids() {
    // without a third column, edge ids are 0-based positions in the edge query
    if let Some(v) = run("SELECT d, edges FROM pgq_bfs('SELECT src, dst FROM knows', 1, 3, 3, 1, 1) ORDER BY d;") {
        assert_eq!(v.trim(), "1|[0,1,2]\n4|[0,1,3]");
    }
}

#[test]
fn csr_cache_sees_updates() {
    let sql = "SELECT count(*) FROM pgq_bfs('SELECT src, dst FROM knows', 4, 1, -1, 0, 1);\nINSERT INTO knows VALUES (4,5,1);\nSELECT count(*) FROM pgq_bfs('SELECT src, dst FROM knows', 4, 1, -1, 0, 1);";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "0\n1");
    }
}

// ---------------------------------------------------------------- graph_table vtab

#[test]
fn graph_table_vtab_columns_and_pushdown() {
    let sql = "CREATE VIRTUAL TABLE fr USING graph_table(graph = g, query = 'MATCH (a:Person)-[k:Knows]->(b:Person) COLUMNS (a.name AS a, b.name AS b, k.w AS w)');\nSELECT a, b, w FROM fr WHERE w >= 3 ORDER BY w;\nSELECT count(*) FROM fr WHERE a = 'c';";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "c|a|3\nc|d|4\n2");
    }
}

#[test]
fn graph_table_vtab_quoted_query() {
    let sql = "CREATE VIRTUAL TABLE q USING graph_table(graph = g, query = 'MATCH (a:Person WHERE a.name = ''a'')-[:Knows]->(b:Person) COLUMNS (b.name AS n)');\nSELECT n FROM q;";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "b");
    }
}

#[test]
fn graph_table_json_graph_in_query() {
    if let Some(v) = run("SELECT value FROM graph_table_json(NULL, 'FROM GRAPH_TABLE (g MATCH (p:Person WHERE p.id = 1) COLUMNS (p.name))');") {
        assert_eq!(v.trim(), r#"{"name":"a"}"#);
    }
}

#[test]
fn graph_table_json_join_lateral() {
    // the function's arguments can come from another table (correlated)
    let sql = "SELECT p.id, json_extract(t.value, '$.n') FROM Person p, graph_table_json('g', 'MATCH (x:Person)-[:Knows]->(y:Person) COLUMNS (x.id AS i, y.name AS n)') t WHERE json_extract(t.value, '$.i') = p.id AND p.id = 3 ORDER BY 2;";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "3|a\n3|d");
    }
}

#[test]
fn pgq_bfs_target_pushdown() {
    let sql = "SELECT d, len, vertices, edges FROM pgq_bfs('SELECT src, dst, rowid FROM knows', 1, 1, -1, 1, 1) WHERE d = 4;\n\
               SELECT d, len FROM pgq_bfs('SELECT src, dst FROM knows', 1, 2, 3, 0, 1) WHERE d IN (1, 2, 5) ORDER BY d;\n\
               SELECT count(*) FROM pgq_bfs('SELECT src, dst FROM knows', 1, 1, -1, 1, 1) WHERE d = 5;";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "4|3|[2,3,4]|[1,2,4]\n1|3\n0");
    }
}

#[test]
fn pgq_bfs_target_pushdown_plan() {
    let sql = "EXPLAIN QUERY PLAN SELECT * FROM pgq_bfs('SELECT src, dst FROM knows', 1, 1, -1, 0, 1) WHERE d = 4;";
    if let Some(v) = run(sql) {
        assert!(v.contains("INDEX 262"), "plan: {v:?}");
    }
}

// ---------------------------------------------------------------- phase 2: selectors, modes, cost

/// Like `gj_engine`, with an extra edge 1->3 (w 10) so several paths exist.
fn gj_paths(q: &str, engine: &str) -> Option<String> {
    run(&format!(
        "INSERT INTO knows VALUES (1,3,10);\nSELECT pgq_engine('{engine}') IS NULL;\nSELECT value FROM graph_table_json('g', '{}') ORDER BY value;",
        q.replace('\'', "''")
    ))
    .map(|s| s.lines().skip(1).collect::<Vec<_>>().join("\n"))
}

macro_rules! golden_paths {
    ($name:ident, [$($e:expr),*], $q:expr, $expected:expr) => {
        #[test]
        fn $name() {
            for e in [$($e),*] {
                if let Some(got) = gj_paths($q, e) {
                    assert_eq!(got.trim(), $expected.trim(), "engine {e}, query: {}", $q);
                }
            }
        }
    };
}

golden_paths!(
    any_cheapest_unbounded,
    ["csr", "auto"],
    "MATCH p = ANY CHEAPEST (a:Person WHERE a.id = 1)-[k:Knows COST k.w]->+(b:Person WHERE b.id = 4) COLUMNS (path_length(p) AS l, path_cost(p) AS c, vertices(p) AS v)",
    r#"{"l":3,"c":7.0,"v":[1,2,3,4]}"#
);
golden_paths!(
    all_shortest_unbounded,
    ["csr"],
    "MATCH p = ALL SHORTEST (a:Person WHERE a.id = 1)-[k:Knows]->+(b:Person WHERE b.id = 4) COLUMNS (vertices(p) AS v, edges(p) AS e)",
    r#"{"v":[1,3,4],"e":[5,4]}"#
);
golden_paths!(
    shortest_k_unbounded,
    ["csr"],
    "MATCH p = SHORTEST 2 (a:Person WHERE a.id = 1)-[k:Knows]->+(b:Person WHERE b.id = 4) COLUMNS (vertices(p) AS v)",
    "{\"v\":[1,2,3,4]}\n{\"v\":[1,3,4]}"
);
golden_paths!(
    shortest_k_bounded,
    ["cte", "csr"],
    "MATCH p = SHORTEST 2 (a:Person WHERE a.id = 1)-[k:Knows]->{1,5}(b:Person WHERE b.id = 4) COLUMNS (vertices(p) AS v)",
    "{\"v\":[1,2,3,4]}\n{\"v\":[1,3,4]}"
);
golden_paths!(
    trail_all,
    ["cte", "csr"],
    "MATCH p = TRAIL (a:Person WHERE a.id = 1)-[k:Knows]->+(b:Person WHERE b.id = 1) COLUMNS (vertices(p) AS v, edges(p) AS e)",
    "{\"v\":[1,2,3,1],\"e\":[1,2,3]}\n{\"v\":[1,3,1],\"e\":[5,3]}"
);
golden_paths!(
    acyclic_no_cycles,
    ["cte", "csr"],
    "MATCH p = ACYCLIC (a:Person WHERE a.id = 1)-[k:Knows]->+(b:Person WHERE b.id = 1) COLUMNS (vertices(p) AS v)",
    ""
);
golden_paths!(
    simple_paths,
    ["cte", "csr"],
    "MATCH p = SIMPLE (a:Person WHERE a.id = 1)-[k:Knows]->+(b:Person) COLUMNS (b.id AS b, path_length(p) AS l)",
    r#"{"b":1,"l":2}
{"b":1,"l":3}
{"b":2,"l":1}
{"b":3,"l":1}
{"b":3,"l":2}
{"b":4,"l":2}
{"b":4,"l":3}"#
);
golden_paths!(
    cheapest_k_bounded,
    ["cte", "csr"],
    "MATCH p = CHEAPEST 2 (a:Person WHERE a.id = 1)-[k:Knows COST k.w]->{1,4}(b:Person WHERE b.id = 3) COLUMNS (path_cost(p) AS c, vertices(p) AS v)",
    "{\"c\":10.0,\"v\":[1,3]}\n{\"c\":3.0,\"v\":[1,2,3]}"
);
golden_paths!(
    acyclic_fixed_pattern,
    ["cte", "csr"],
    "MATCH ACYCLIC (a:Person)-[k:Knows]->(b:Person)-[j:Knows]->(c:Person) COLUMNS (a.id AS a, c.id AS c)",
    r#"{"a":1,"c":3}
{"a":1,"c":4}
{"a":2,"c":1}
{"a":2,"c":4}
{"a":3,"c":2}"#
);

#[test]
fn cte_rejects_unbounded_walk_selector() {
    let sql = "SELECT pgq_engine('cte') IS NULL;\nSELECT value FROM graph_table_json('g', 'MATCH ALL SHORTEST (a:Person)-[k:Knows]->+(b:Person) COLUMNS (b.id)');";
    if let Some(v) = run(sql) {
        assert!(v.contains("needs the CSR engine"), "{v}");
    }
}

const COST_GRAPH: &str = "CREATE TABLE r(s INT, d INT, w REAL);\n\
    INSERT INTO r VALUES (1,2,0.5),(2,4,0.25),(1,4,2.0);\n\
    SELECT pgq_create_graph('CREATE PROPERTY GRAPH h VERTEX TABLES (Person) EDGE TABLES (r SOURCE KEY (s) REFERENCES Person (id) DESTINATION KEY (d) REFERENCES Person (id) LABEL R COST w)') IS NOT NULL;\n";

#[test]
fn ddl_cost_column() {
    let sql = format!(
        "{COST_GRAPH}SELECT value FROM graph_table_json('h', 'MATCH p = ANY CHEAPEST (a:Person WHERE a.id = 1)-[e:R]->+(b:Person WHERE b.id = 4) COLUMNS (path_cost(p) AS c, vertices(p) AS v)');\n\
         SELECT json_extract(pgq_describe_graph('h'), '$.edges[0].cost');"
    );
    if let Some(v) = run(&sql) {
        assert_eq!(v.trim(), "1\n{\"c\":0.75,\"v\":[1,2,4]}\nw");
    }
}

#[test]
fn negative_cost_is_an_error() {
    for e in ["cte", "csr"] {
        let sql = format!(
            "{COST_GRAPH}UPDATE r SET w = -1 WHERE s = 2;\nSELECT pgq_engine('{e}') IS NULL;\n\
             SELECT value FROM graph_table_json('h', 'MATCH p = ANY CHEAPEST (a:Person WHERE a.id = 1)-[e:R]->{{1,3}}(b:Person) COLUMNS (path_cost(p) AS c)');"
        );
        if let Some(v) = run(&sql) {
            assert!(v.starts_with("ERR") && v.contains(">= 0"), "{e}: {v}");
        }
    }
}

#[test]
fn config_and_cache_stats() {
    let sql = "SELECT pgq_config('max_paths');\n\
               SELECT pgq_config('max_paths', 7);\n\
               SELECT pgq_config('engine', 'csr');\n\
               SELECT pgq_engine();\n\
               SELECT count(*) FROM graph_table_json('g', 'MATCH (a:Person)-[k:Knows]->(b) COLUMNS (b.id)');\n\
               SELECT count(*) FROM graph_table_json('g', 'MATCH (a:Person)-[k:Knows]->(b) COLUMNS (b.id)');\n\
               SELECT json_extract(pgq_cache_stats(), '$.hits') >= 1, json_extract(pgq_cache_stats(), '$.plans') >= 1;\n\
               SELECT pgq_cache_clear();\n\
               SELECT json_extract(pgq_cache_stats(), '$.plans');";
    if let Some(v) = run(sql) {
        let lines: Vec<&str> = v.lines().collect();
        assert_eq!(lines, ["1000000", "7", "csr", "csr", "4", "4", "1|1", "1", "0"], "{v}");
    }
    let sql = "SELECT pgq_config('max_paths', 3) IS NULL;\n\
               SELECT value FROM graph_table_json('g', 'MATCH ALL (a:Person WHERE a.id = 1)-[k:Knows]->{1,9}(b) COLUMNS (b.id)');";
    if let Some(v) = run(sql) {
        assert!(v.starts_with("ERR") && v.contains("max_paths"), "{v}");
    }
}

#[test]
fn streaming_limit_and_interleaved_cursors() {
    let sql = "SELECT count(*) FROM (SELECT value FROM graph_table_json('g', 'MATCH (a:Person)-[k:Knows]->(b) COLUMNS (b.id)') LIMIT 2);\n\
               SELECT count(*) FROM graph_table_json('g', 'MATCH (a:Person) COLUMNS (a.id)') x, graph_table_json('g', 'MATCH (a:Person) COLUMNS (a.id)') y;";
    if let Some(v) = run(sql) {
        assert_eq!(v.trim(), "2\n25");
    }
}

#[test]
fn rollback_does_not_leave_stale_csr() {
    let q = "MATCH ANY SHORTEST (a:Person WHERE a.id = 4)-[k:Knows]->+(b:Person) COLUMNS (b.id)";
    let sql = format!(
        "SELECT pgq_engine('csr') IS NULL;\n\
         SELECT count(*) FROM graph_table_json('g', '{q}');\n\
         BEGIN; INSERT INTO knows VALUES (4,5,1);\n\
         SELECT count(*) FROM graph_table_json('g', '{q}');\n\
         ROLLBACK;\n\
         SELECT count(*) FROM graph_table_json('g', '{q}');"
    );
    if let Some(v) = run(&sql) {
        assert_eq!(v.lines().skip(1).collect::<Vec<_>>().join(","), "0,1,0");
    }
}

// ---------------------------------------------------------------- key-space traversal

#[test]
fn keyspace_plan_skips_destination_join() {
    let q = "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{1,3}(b:Person) COLUMNS (b.id AS id)";
    if let Some(s) = run(&format!("SELECT pgq_to_sql('g', '{q}', 'csr');")) {
        assert!(s.contains(", 'SELECT rowid FROM \"Person\"')") && !s.contains("AS \"b\""), "{s}");
    }
}

/// After DML breaks edge completeness (a dangling destination key and a
/// deleted intermediate vertex), the key-space plan must still match the CTE.
#[test]
fn keyspace_matches_cte_with_dangling_keys() {
    let dml = "INSERT INTO knows VALUES (2,9,1); DELETE FROM Person WHERE id = 3;";
    for q in [
        "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{1,3}(b:Person) COLUMNS (b.id AS id)",
        "MATCH p = ANY SHORTEST (a:Person WHERE a.id = 1)-[:Knows]->{1,4}(b:Person) COLUMNS (b.id AS id, path_length(p) AS len)",
        "MATCH (a:Person WHERE a.id = 1)-[:Knows]->{1,3}(b:Person WHERE b.id = 9) COLUMNS (b.id AS id)",
        "MATCH (a:Person WHERE a.id = 4)<-[:Knows]-{1,3}(b:Person) COLUMNS (b.id AS id)",
    ] {
        let mut got = Vec::new();
        for e in ["cte", "csr"] {
            let sql = format!(
                "{dml}\nSELECT pgq_engine('{e}') IS NULL;\nSELECT value FROM graph_table_json('g', '{}') ORDER BY value;",
                q.replace('\'', "''")
            );
            match run(&sql) {
                Some(s) => got.push(s.lines().skip(1).collect::<Vec<_>>().join("\n")),
                None => return,
            }
        }
        assert_eq!(got[0], got[1], "query: {q}");
        assert!(!got[0].contains("ERR"), "{}", got[0]);
    }
}

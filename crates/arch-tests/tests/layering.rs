//! Enforces docs/ddd/layering.md. A failure here means a dependency rule was
//! broken; change the rule (and the docs/ADR) consciously, not the test.

use arch_tests::{closure, lock_graph, rust_files, workspace_root};
use std::collections::BTreeSet;

/// Domain crates: must be SQLite-free.
const DOMAIN: &[&str] = &["pgq-parser", "pgq-catalog", "pgq-planner", "pgq-csr"];
const WORKSPACE: &[&str] = &["pgq-parser", "pgq-catalog", "pgq-planner", "pgq-csr", "sqlitepgq", "arch-tests"];

/// Allowed direct dependency edges between workspace crates.
const ALLOWED: &[(&str, &[&str])] = &[
    ("pgq-parser", &[]),
    ("pgq-csr", &[]),
    ("pgq-catalog", &["pgq-parser"]),
    ("pgq-planner", &["pgq-parser", "pgq-catalog"]),
    ("sqlitepgq", &["pgq-parser", "pgq-catalog", "pgq-planner", "pgq-csr"]),
    ("arch-tests", &[]),
];

fn is_sqlite_crate(n: &str) -> bool {
    n == "rusqlite" || n.starts_with("libsqlite3") || n.starts_with("sqlite")
}

fn graph() -> std::collections::BTreeMap<String, BTreeSet<String>> {
    let lock = std::fs::read_to_string(workspace_root().join("Cargo.lock")).expect("Cargo.lock");
    lock_graph(&lock)
}

#[test]
fn domain_crates_do_not_reach_sqlite() {
    let g = graph();
    for c in DOMAIN {
        assert!(g.contains_key(*c), "{c} missing from Cargo.lock");
        let bad: Vec<_> = closure(&g, c).into_iter().filter(|d| is_sqlite_crate(d)).collect();
        assert!(bad.is_empty(), "domain crate {c} depends (transitively) on SQLite crates {bad:?}");
    }
}

#[test]
fn host_crate_is_the_only_sqlite_user() {
    let g = graph();
    assert!(closure(&g, "sqlitepgq").contains("rusqlite"), "lock parser broken: sqlitepgq should reach rusqlite");
    for c in WORKSPACE.iter().filter(|c| **c != "sqlitepgq") {
        assert!(!closure(&g, c).iter().any(|d| is_sqlite_crate(d)), "{c} must not depend on SQLite");
    }
}

#[test]
fn workspace_dependency_edges_are_allowed() {
    let g = graph();
    let ws: BTreeSet<&str> = WORKSPACE.iter().copied().collect();
    for (c, allowed) in ALLOWED {
        let direct: BTreeSet<&str> = g[*c].iter().map(String::as_str).filter(|d| ws.contains(d)).collect();
        let extra: Vec<_> = direct.iter().filter(|d| !allowed.contains(d)).collect();
        assert!(extra.is_empty(), "{c} has forbidden workspace dependencies {extra:?} (allowed: {allowed:?})");
    }
    // Traversal is independent of every other context.
    assert!(closure(&g, "pgq-csr").iter().all(|d| !ws.contains(d.as_str())));
}

const FORBIDDEN_IN_DOMAIN: &[&str] = &["rusqlite", "libsqlite3", "ffi::", "sqlite3_"];

fn scan(dirs: &[&str], forbidden: &[&str]) -> Vec<String> {
    let root = workspace_root();
    let mut hits = Vec::new();
    for d in dirs {
        for f in rust_files(&root.join(d)) {
            let src = std::fs::read_to_string(&f).unwrap();
            for (i, line) in src.lines().enumerate() {
                for w in forbidden {
                    if line.contains(w) {
                        hits.push(format!(
                            "{}:{}: `{w}`: {}",
                            f.strip_prefix(&root).unwrap().display(),
                            i + 1,
                            line.trim()
                        ));
                    }
                }
            }
        }
    }
    hits
}

#[test]
fn domain_sources_have_no_sqlite_or_ffi() {
    let dirs: Vec<String> = DOMAIN.iter().map(|c| format!("crates/{c}/src")).collect();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let hits = scan(&dirs, FORBIDDEN_IN_DOMAIN);
    assert!(hits.is_empty(), "SQLite/FFI references in domain code:\n{}", hits.join("\n"));
}

#[test]
fn application_layer_has_no_sqlite_or_infrastructure() {
    let mut forbidden = FORBIDDEN_IN_DOMAIN.to_vec();
    forbidden.extend(["crate::infrastructure", "crate::interface", "Connection"]);
    let hits = scan(&["crates/sqlitepgq/src/application"], &forbidden);
    assert!(hits.is_empty(), "application layer must only use domain types and ports:\n{}", hits.join("\n"));
}

#[test]
fn infrastructure_does_not_depend_on_interface() {
    let hits = scan(&["crates/sqlitepgq/src/infrastructure"], &["crate::interface", "crate::catalog"]);
    assert!(hits.is_empty(), "infrastructure must not use the interface layer or the facade:\n{}", hits.join("\n"));
}

#[test]
fn raw_ffi_only_at_the_edges() {
    // Raw C API use is confined to the interface layer and the streaming adapter.
    let root = workspace_root();
    let allowed = ["crates/sqlitepgq/src/interface/", "crates/sqlitepgq/src/infrastructure/stream.rs"];
    let mut hits = Vec::new();
    for f in rust_files(&root.join("crates/sqlitepgq/src")) {
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if allowed.iter().any(|a| rel.starts_with(a)) {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if code.contains("ffi::") || code.contains("extern \"C\"") {
                hits.push(format!("{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "raw SQLite FFI outside interface/ and infrastructure/stream.rs:\n{}", hits.join("\n"));
}

#[test]
fn catalog_tables_only_in_infrastructure() {
    let root = workspace_root();
    let tables = ["_pgq_graph", "_pgq_vertex", "_pgq_edge", "_pgq_label", "_pgq_meta"];
    let mut hits = Vec::new();
    for f in rust_files(&root.join("crates/sqlitepgq/src")) {
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if rel.starts_with("crates/sqlitepgq/src/infrastructure/") {
            continue;
        }
        let src = std::fs::read_to_string(&f).unwrap();
        for (i, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if tables.iter().any(|t| code.contains(t)) {
                hits.push(format!("{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "catalog tables used outside sqlitepgq/src/infrastructure:\n{}", hits.join("\n"));
}

#[test]
fn lock_parser_self_check() {
    let g = lock_graph(
        "[[package]]\nname = \"a\"\ndependencies = [\n \"b 1.0.0\",\n \"c\",\n]\n\n[[package]]\nname = \"b\"\ndependencies = [\"c\"]\n\n[[package]]\nname = \"c\"\n",
    );
    assert_eq!(closure(&g, "a"), ["b", "c"].iter().map(|s| s.to_string()).collect());
}

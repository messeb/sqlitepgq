//! Architecture tests for the SQLitePGQ workspace (see `docs/ddd/layering.md`).
//! The checks live in `tests/layering.rs`; this crate has no runtime code
//! except the small `Cargo.lock` reader used by the tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Workspace root (two levels above this crate).
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

/// `package name -> direct dependency names` from `Cargo.lock`.
/// Entries like `"serde 1.0.1"` or `"serde 1.0.1 (registry+...)"` are reduced to the name.
pub fn lock_graph(lock: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut g: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    let mut in_deps = false;
    for line in lock.lines() {
        let l = line.trim();
        if l == "[[package]]" {
            name = None;
            in_deps = false;
        } else if let Some(v) = l.strip_prefix("name = ") {
            let n = v.trim_matches('"').to_string();
            g.entry(n.clone()).or_default();
            name = Some(n);
        } else if let Some(rest) = l.strip_prefix("dependencies = [") {
            in_deps = true;
            // single-line form: dependencies = ["a", "b"]
            for d in rest.trim_end_matches(']').split(',') {
                add_dep(&mut g, &name, d);
            }
            if l.ends_with(']') {
                in_deps = false;
            }
        } else if in_deps {
            if l.starts_with(']') {
                in_deps = false;
            } else {
                add_dep(&mut g, &name, l);
            }
        }
    }
    g
}

fn add_dep(g: &mut BTreeMap<String, BTreeSet<String>>, owner: &Option<String>, raw: &str) {
    let d = raw.trim().trim_end_matches(',').trim_matches('"');
    let d = d.split_whitespace().next().unwrap_or("");
    if let (Some(o), false) = (owner, d.is_empty()) {
        g.entry(o.clone()).or_default().insert(d.to_string());
    }
}

/// All packages reachable from `root` (excluding `root`).
pub fn closure(g: &BTreeMap<String, BTreeSet<String>>, root: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&str> = vec![root];
    while let Some(p) = stack.pop() {
        for d in g.get(p).into_iter().flatten() {
            if seen.insert(d.clone()) {
                stack.push(d);
            }
        }
    }
    seen
}

/// Every `.rs` file under `dir` (recursive). Missing dirs yield nothing.
pub fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

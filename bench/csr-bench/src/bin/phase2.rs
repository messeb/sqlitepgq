//! Phase 2 pure-Rust benchmarks: Dijkstra, ALL SHORTEST, k shortest, TRAIL/ACYCLIC enumeration.
//! usage: cargo run --release --manifest-path bench/csr-bench/Cargo.toml --bin phase2 -- [db] [baseline.json]
use pgq_csr::{Csr, PathMode, PathQuery, PathSpec, Selector, UNBOUNDED};
use rusqlite::Connection;
use std::hint::black_box;
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// deterministic weight 1..=10 per edge ordinal (splitmix64)
fn weight(i: usize) -> f64 {
    let mut z = (i as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z % 10 + 1) as f64
}

/// time `f` over every (start, target) pair; returns (median ms, median result size)
fn run<F: FnMut(i64, i64) -> usize>(pairs: &[(i64, i64)], reps: usize, mut f: F) -> (f64, f64) {
    let (mut ts, mut ns) = (vec![], vec![]);
    for &(a, b) in pairs {
        let mut n = 0;
        let t = Instant::now();
        for _ in 0..reps {
            n = black_box(f(a, b));
        }
        ts.push(t.elapsed().as_secs_f64() * 1e3 / reps as f64);
        ns.push(n as f64);
    }
    (median(ts), median(ns))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let db = args.get(1).cloned().unwrap_or("bench/data/social.db".into());
    let bj = args.get(2).cloned().unwrap_or("bench/baseline.json".into());
    let json = std::fs::read_to_string(&bj).expect("baseline.json");
    let grab = |key: &str| -> Vec<i64> {
        let i = json.find(&format!("\"{key}\"")).unwrap();
        let a = i + json[i..].find('[').unwrap() + 1;
        let b = a + json[a..].find(']').unwrap();
        json[a..b].split(',').map(|s| s.trim().parse().unwrap()).collect()
    };
    let pairs: Vec<(i64, i64)> = grab("starts").into_iter().zip(grab("targets")).collect();

    let conn = Connection::open(&db).unwrap();
    let mut st = conn.prepare("SELECT src, dst FROM knows").unwrap();
    let edges: Vec<(i64, i64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
    let w: Vec<f64> = (0..edges.len()).map(weight).collect();
    let t = Instant::now();
    let g = Csr::from_edges(edges);
    let build = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let gw = g.clone().with_weights(w.clone()).unwrap();
    let wbuild = t.elapsed().as_secs_f64() * 1e3;
    println!("build {build:.1} ms, attach weights {wbuild:.1} ms, nodes {}, edges {}", g.num_nodes(), g.num_edges());
    println!();
    println!("| operation | median ms | median rows |");
    println!("|--|--|--|");
    let row = |name: &str, (ms, n): (f64, f64)| println!("| {name} | {ms:.3} | {n} |");

    let mut s = gw.searcher();
    row("Dijkstra a->b (weights 1..10)", run(&pairs, 20, |a, b| s.cheapest_path(a, b).map_or(0, |p| p.edges.len())));
    row("Dijkstra single-source, all vertices", run(&pairs, 3, |a, _| s.cheapest_paths_from(a, f64::INFINITY).len()));
    row("Dijkstra single-source, cost <= 10", run(&pairs, 20, |a, _| s.cheapest_paths_from(a, 10.0).len()));
    let mut s = g.searcher();
    row("BFS shortest a->b (reference)", run(&pairs, 20, |a, b| s.shortest_path(a, b).map_or(0, |p| p.0.len())));
    row("ALL SHORTEST a->b: count only", run(&pairs, 20, |a, b| s.all_shortest_walks(a, b, 0, UNBOUNDED).total() as usize));
    row("ALL SHORTEST a->b: enumerate all", run(&pairs, 5, |a, b| s.all_shortest_walks(a, b, 0, UNBOUNDED).count()));
    row("ALL SHORTEST a->b: first 10", run(&pairs, 20, |a, b| s.all_shortest_walks(a, b, 0, UNBOUNDED).take(10).count()));
    row("ALL SHORTEST from a, {1,3}, all dsts", run(&pairs, 3, |a, _| s.all_shortest_walks_from(a, 1, 3).count()));
    for k in [1usize, 10] {
        row(&format!("k shortest walks a->b, k={k} (hops)"), run(&pairs, 5, |a, b| s.k_shortest_walks(a, b, k, false).len()));
        row(&format!("Yen k shortest paths a->b, k={k} (hops)"), run(&pairs, 3, |a, b| s.k_shortest_paths(a, b, k, false).len()));
    }
    let mut sw = gw.searcher();
    row("Yen k=10 a->b (weights)", run(&pairs, 3, |a, b| sw.k_shortest_paths(a, b, 10, true).len()));
    row("k shortest walks k=10 a->b (weights)", run(&pairs, 3, |a, b| sw.k_shortest_walks(a, b, 10, true).len()));
    for (mode, name) in [(PathMode::Trail, "TRAIL"), (PathMode::Acyclic, "ACYCLIC"), (PathMode::Simple, "SIMPLE")] {
        for max in [2u32, 3, 4] {
            let reps = if max == 4 { 1 } else { 5 };
            row(
                &format!("{name} enumerate from a, {{1,{max}}}"),
                run(&pairs, reps, |a, _| g.enumerate_paths(a, &PathQuery::new(mode).min_len(1).max_len(max)).unwrap().count()),
            );
        }
        row(
            &format!("{name} a->b {{1,6}} (target pruning)"),
            run(&pairs, 1, |a, b| g.enumerate_paths(a, &PathQuery::new(mode).min_len(1).max_len(6).end(b)).unwrap().count()),
        );
    }
    let mut s = g.searcher();
    for sel in [Selector::AnyShortest, Selector::ShortestK(3), Selector::AllShortest] {
        let spec = |b| PathSpec {
            min: 1, max: 6, mode: PathMode::Acyclic, selector: sel, target: Some(b),
            weights: None, edge_keys: None, limit: 10_000_000,
        };
        row(&format!("paths(): ACYCLIC {sel:?} a->b {{1,6}}"), run(&pairs, 3, |a, b| s.paths(a, &spec(b)).unwrap().len()));
    }
    let spec = |b| PathSpec {
        min: 1, max: 6, mode: PathMode::Acyclic, selector: Selector::AnyCheapest, target: Some(b),
        weights: Some(&w), edge_keys: None, limit: 10_000_000,
    };
    row("paths(): ACYCLIC ANY CHEAPEST a->b {1,6}", run(&pairs, 1, |a, b| s.paths(a, &spec(b)).unwrap().len()));
}

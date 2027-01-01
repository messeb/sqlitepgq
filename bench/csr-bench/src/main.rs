//! Pure-Rust CSR benchmark over the same DB/start vertices as bench/baseline.py.
//! usage: cargo run --release --manifest-path bench/csr-bench/Cargo.toml -- [db] [baseline.json]
use pgq_csr::Csr;
use rusqlite::Connection;
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let db = args.get(1).cloned().unwrap_or("bench/data/social.db".into());
    let bj = args.get(2).cloned().unwrap_or("bench/baseline.json".into());
    let json = std::fs::read_to_string(&bj).expect("baseline.json");
    // tiny ad-hoc parse of "starts": [..] and "targets": [..]
    let grab = |key: &str| -> Vec<i64> {
        let i = json.find(&format!("\"{key}\"")).unwrap();
        let a = i + json[i..].find('[').unwrap() + 1;
        let b = a + json[a..].find(']').unwrap();
        json[a..b].split(',').map(|s| s.trim().parse().unwrap()).collect()
    };
    let (starts, targets) = (grab("starts"), grab("targets"));

    let conn = Connection::open(&db).unwrap();
    let t = Instant::now();
    let mut st = conn.prepare("SELECT src, dst FROM knows").unwrap();
    let edges: Vec<(i64, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let load_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let g = Csr::from_edges(edges);
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    println!(
        "load {:.1} ms, build {:.1} ms, nodes {}, edges {}, mem {:.1} MiB",
        load_ms, build_ms, g.num_nodes(), g.num_edges(), g.memory_bytes() as f64 / 1048576.0
    );
    let reps = 20;
    println!("| hops | bfs (ms) | bfs_walk (ms) | shortest_path (ms) | reached |");
    println!("|--|--|--|--|--|");
    for k in 1..=6u32 {
        let mut s = g.searcher();
        let (mut tb, mut tw, mut tp, mut reached) = (vec![], vec![], vec![], vec![]);
        for (&a, &b) in starts.iter().zip(&targets) {
            let t = Instant::now();
            let mut n = 0;
            for _ in 0..reps { n = s.bfs(a, 1, k).len(); }
            tb.push(t.elapsed().as_secs_f64() * 1e3 / reps as f64);
            reached.push(n as f64);
            let t = Instant::now();
            for _ in 0..reps { std::hint::black_box(s.bfs_walk(a, 1, k)); }
            tw.push(t.elapsed().as_secs_f64() * 1e3 / reps as f64);
            let t = Instant::now();
            for _ in 0..reps {
                // bounded shortest path: same answer as the sp_union CTE
                let d = s.shortest_path(a, b).map(|p| p.0.len() - 1).filter(|&d| d as u32 <= k);
                std::hint::black_box(d);
            }
            tp.push(t.elapsed().as_secs_f64() * 1e3 / reps as f64);
        }
        println!(
            "| {k} | {:.3} | {:.3} | {:.3} | {} |",
            median(tb), median(tw), median(tp), median(reached)
        );
    }
}

use pgq_csr::{Csr, UNBOUNDED};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

fn naive_adj(edges: &[(i64, i64)], undirected: bool) -> HashMap<i64, Vec<i64>> {
    let mut adj: HashMap<i64, Vec<i64>> = HashMap::new();
    for &(s, d) in edges {
        adj.entry(s).or_default().push(d);
        adj.entry(d).or_default();
        if undirected {
            adj.entry(d).or_default().push(s);
        }
    }
    adj
}

fn naive_dist(adj: &HashMap<i64, Vec<i64>>, start: i64) -> BTreeMap<i64, u32> {
    let mut dist = BTreeMap::new();
    if !adj.contains_key(&start) {
        return dist;
    }
    dist.insert(start, 0);
    let mut q = VecDeque::from([start]);
    while let Some(v) = q.pop_front() {
        let d = dist[&v];
        for &w in &adj[&v] {
            if let std::collections::btree_map::Entry::Vacant(e) = dist.entry(w) {
                e.insert(d + 1);
                q.push_back(w);
            }
        }
    }
    dist
}

fn edges_strategy() -> impl Strategy<Value = Vec<(i64, i64)>> {
    // sparse-ish ids with gaps and negatives to exercise remapping
    prop::collection::vec(((-5i64..25).prop_map(|x| x * 7), (-5i64..25).prop_map(|x| x * 7)), 0..80)
}

proptest! {
    #[test]
    fn bfs_matches_naive(edges in edges_strategy(), start in (-5i64..25).prop_map(|x| x*7),
                         min in 0u32..4, span in 0u32..5, undirected in any::<bool>()) {
        let g = if undirected { Csr::from_edges_undirected(edges.clone()) } else { Csr::from_edges(edges.clone()) };
        let adj = naive_adj(&edges, undirected);
        let max = min + span;
        let expect: BTreeSet<(i64, u32)> = naive_dist(&adj, start).into_iter()
            .filter(|&(_, d)| d >= min && d <= max).collect();
        let got_vec = g.bfs(start, min, max);
        let got: BTreeSet<(i64, u32)> = got_vec.iter().copied().collect();
        prop_assert_eq!(got.len(), got_vec.len(), "duplicates in bfs output");
        prop_assert_eq!(got, expect);
        // BFS order: depths non-decreasing
        prop_assert!(got_vec.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn unbounded_bfs_is_full_reachability(edges in edges_strategy(), start in (-5i64..25).prop_map(|x| x*7)) {
        let g = Csr::from_edges(edges.clone());
        let expect: BTreeSet<(i64,u32)> = naive_dist(&naive_adj(&edges, false), start).into_iter().collect();
        let got: BTreeSet<(i64,u32)> = g.bfs(start, 0, UNBOUNDED).into_iter().collect();
        prop_assert_eq!(got, expect);
    }

    #[test]
    fn multi_matches_single(edges in edges_strategy(),
                            starts in prop::collection::vec((-5i64..25).prop_map(|x| x*7), 0..100),
                            min in 0u32..3, span in 0u32..4) {
        let g = Csr::from_edges(edges);
        let max = min + span;
        let got: BTreeSet<(i64,i64,u32)> = g.bfs_multi(&starts, min, max).into_iter().collect();
        let mut expect = BTreeSet::new();
        for &s in &starts {
            for (v, d) in g.bfs(s, min, max) { expect.insert((s, v, d)); }
        }
        prop_assert_eq!(got, expect);
    }

    #[test]
    fn walk_matches_level_sets(edges in edges_strategy(), start in (-5i64..25).prop_map(|x| x*7),
                               min in 0u32..3, span in 0u32..5) {
        let g = Csr::from_edges(edges.clone());
        let adj = naive_adj(&edges, false);
        let max = min + span;
        let mut expect = BTreeSet::new();
        if adj.contains_key(&start) {
            let mut level: BTreeSet<i64> = [start].into();
            for k in 0..=max {
                if k >= min { for &v in &level { expect.insert((v, k)); } }
                level = level.iter().flat_map(|v| adj[v].iter().copied()).collect();
            }
        }
        let got_vec = g.bfs_walk(start, min, max);
        let got: BTreeSet<(i64,u32)> = got_vec.iter().copied().collect();
        prop_assert_eq!(got.len(), got_vec.len());
        prop_assert_eq!(got, expect);
    }

    #[test]
    fn shortest_path_valid(edges in edges_strategy(), a in (-5i64..25).prop_map(|x| x*7),
                           b in (-5i64..25).prop_map(|x| x*7), undirected in any::<bool>()) {
        let g = if undirected { Csr::from_edges_undirected(edges.clone()) } else { Csr::from_edges(edges.clone()) };
        let dist = naive_dist(&naive_adj(&edges, undirected), a);
        match (g.shortest_path_with_edges(a, b), dist.get(&b)) {
            (None, None) => {}
            (Some((path, eids)), Some(&d)) => {
                prop_assert_eq!(path.len() as u32, d + 1);
                prop_assert_eq!(eids.len() as u32, d);
                prop_assert_eq!(path[0], a);
                prop_assert_eq!(*path.last().unwrap(), b);
                for (i, &e) in eids.iter().enumerate() {
                    let (s, t) = edges[e];
                    let (x, y) = (path[i], path[i + 1]);
                    prop_assert!((s, t) == (x, y) || (undirected && (t, s) == (x, y)));
                }
            }
            (got, exp) => prop_assert!(false, "mismatch: got {:?}, expected dist {:?}", got, exp),
        }
    }

    #[test]
    fn reverse_twice_same_adjacency(edges in edges_strategy()) {
        let g = Csr::from_edges(edges);
        let rr = g.reverse().reverse();
        for &v in g.node_ids() {
            let mut a: Vec<i64> = g.neighbors(v).collect(); a.sort();
            let mut b: Vec<i64> = rr.neighbors(v).collect(); b.sort();
            prop_assert_eq!(a, b);
        }
    }

    #[test]
    fn shortest_walks_match_bfs_walk(edges in edges_strategy(), start in (-5i64..25).prop_map(|x| x*7),
                                     end in (-5i64..25).prop_map(|x| x*7),
                                     min in 0u32..4, span in 0u32..5, undirected in any::<bool>()) {
        let g = if undirected { Csr::from_edges_undirected(edges.clone()) } else { Csr::from_edges(edges.clone()) };
        let max = min + span;
        let mut expect: BTreeMap<i64, u32> = BTreeMap::new();
        for (v, k) in g.bfs_walk(start, min, max) {
            let e = expect.entry(v).or_insert(k);
            *e = (*e).min(k);
        }
        let got_vec = g.shortest_walks(start, min, max);
        let got: BTreeMap<i64, u32> = got_vec.iter().copied().collect();
        prop_assert_eq!(got.len(), got_vec.len(), "duplicates");
        prop_assert!(got_vec.windows(2).all(|w| w[0].1 <= w[1].1));
        prop_assert_eq!(&got, &expect);
        // min == 0 must equal plain BFS
        if min == 0 {
            let b: BTreeMap<i64,u32> = g.bfs(start, 0, max).into_iter().collect();
            prop_assert_eq!(&got, &b);
        }
        // unbounded: equals a large finite bound (graph has <= 30 vertices)
        let unb: BTreeMap<i64,u32> = g.shortest_walks(start, min, UNBOUNDED).into_iter().collect();
        let big: BTreeMap<i64,u32> = g.bfs_walk(start, min, min + 64).into_iter()
            .fold(BTreeMap::new(), |mut m, (v,k)| { let e = m.entry(v).or_insert(k); *e = (*e).min(k); m });
        prop_assert_eq!(unb, big);
        // path witness
        match (g.shortest_walk_path(start, end, min, max), expect.get(&end)) {
            (None, None) => {}
            (Some((path, eids)), Some(&k)) => {
                prop_assert_eq!(eids.len() as u32, k);
                prop_assert_eq!(path.len() as u32, k + 1);
                prop_assert_eq!(path[0], start);
                prop_assert_eq!(*path.last().unwrap(), end);
                for (i, &e) in eids.iter().enumerate() {
                    let (s, t) = edges[e];
                    let (x, y) = (path[i], path[i + 1]);
                    prop_assert!((s, t) == (x, y) || (undirected && (t, s) == (x, y)));
                }
            }
            (got, exp) => prop_assert!(false, "mismatch {:?} vs {:?}", got, exp),
        }
    }

    #[test]
    fn walks_with_paths_consistent(edges in edges_strategy(), start in (-5i64..25).prop_map(|x| x*7),
                                   min in 0u32..4, span in 0u32..5) {
        let g = Csr::from_edges(edges.clone());
        let max = min + span;
        let mut s = g.searcher();
        // reuse the searcher across different min values to test buffer resets
        let _ = s.shortest_walks(start, min + 1, max + 1);
        let plain = s.shortest_walks(start, min, max);
        let full = s.shortest_walks_with_paths(start, min, max);
        prop_assert_eq!(plain.len(), full.len());
        for ((v, d), (v2, d2, path, eids)) in plain.iter().zip(&full) {
            prop_assert_eq!((v, d), (v2, d2));
            prop_assert_eq!(path.len() as u32, d + 1);
            prop_assert_eq!(path[0], start);
            prop_assert_eq!(path.last(), Some(v));
            for (i, &e) in eids.iter().enumerate() {
                prop_assert_eq!(edges[e], (path[i], path[i + 1]));
            }
            prop_assert_eq!(s.shortest_walk_len(start, *v, min, max), Some(*d));
        }
    }
}

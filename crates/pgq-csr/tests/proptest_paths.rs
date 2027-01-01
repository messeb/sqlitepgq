//! Brute-force cross-checks for weighted / all-shortest / k-shortest / path-mode APIs.
use pgq_csr::*;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

type P = (Vec<i64>, Vec<usize>);

#[derive(Clone, Debug)]
struct G {
    edges: Vec<(i64, i64)>,
    weights: Vec<f64>,
    undirected: bool,
}

impl G {
    fn csr(&self) -> Csr {
        let c = if self.undirected {
            Csr::from_edges_undirected(self.edges.clone())
        } else {
            Csr::from_edges(self.edges.clone())
        };
        c.with_weights(self.weights.clone()).unwrap()
    }
    /// out-steps of v: (w, ordinal)
    fn steps(&self, v: i64) -> Vec<(i64, usize)> {
        let mut r = vec![];
        for (i, &(s, d)) in self.edges.iter().enumerate() {
            if s == v {
                r.push((d, i));
            }
            if self.undirected && d == v && s != d {
                r.push((s, i));
            }
        }
        r
    }
    fn nodes(&self) -> BTreeSet<i64> {
        self.edges.iter().flat_map(|&(a, b)| [a, b]).collect()
    }
    fn cost(&self, e: &[usize]) -> f64 {
        e.iter().map(|&i| self.weights[i]).sum()
    }
}

fn mode_ok(mode: PathMode, v: &[i64], e: &[usize], keys: Option<&[u32]>) -> bool {
    match mode {
        PathMode::Walk => true,
        PathMode::Trail => {
            let k: Vec<usize> = e.iter().map(|&o| keys.map_or(o, |k| k[o] as usize)).collect();
            k.iter().collect::<BTreeSet<_>>().len() == k.len()
        }
        PathMode::Acyclic => v.iter().collect::<BTreeSet<_>>().len() == v.len(),
        PathMode::Simple => {
            let inner = if v.len() > 1 && v[0] == *v.last().unwrap() { &v[..v.len() - 1] } else { v };
            inner.iter().collect::<BTreeSet<_>>().len() == inner.len()
        }
    }
}

/// all walks from start with len <= max that satisfy `mode` (prefix-closed check)
fn brute(g: &G, start: i64, max: u32, mode: PathMode, keys: Option<&[u32]>) -> Vec<P> {
    let mut out = vec![];
    if !g.nodes().contains(&start) {
        return out;
    }
    let mut stack: Vec<P> = vec![(vec![start], vec![])];
    while let Some((v, e)) = stack.pop() {
        if !mode_ok(mode, &v, &e, keys) {
            continue;
        }
        out.push((v.clone(), e.clone()));
        let closed = mode == PathMode::Simple && v.len() > 1 && v[0] == *v.last().unwrap();
        if e.len() as u32 >= max || closed {
            continue;
        }
        for (w, o) in g.steps(*v.last().unwrap()) {
            let mut v2 = v.clone();
            v2.push(w);
            let mut e2 = e.clone();
            e2.push(o);
            stack.push((v2, e2));
        }
    }
    out
}

fn graph_strategy() -> impl Strategy<Value = G> {
    (prop::collection::vec((0i64..6, 0i64..6), 0..11), any::<bool>(), prop::collection::vec(0u8..4, 11)).prop_map(
        |(e, u, w)| {
            let e: Vec<(i64, i64)> = e.into_iter().map(|(a, b)| (a * 3, b * 3)).collect();
            let weights = (0..e.len()).map(|i| w[i] as f64).collect();
            G { edges: e, weights, undirected: u }
        },
    )
}

fn mode_strategy() -> impl Strategy<Value = PathMode> {
    prop_oneof![Just(PathMode::Walk), Just(PathMode::Trail), Just(PathMode::Acyclic), Just(PathMode::Simple)]
}

fn selector_strategy() -> impl Strategy<Value = Selector> {
    prop_oneof![
        Just(Selector::All),
        Just(Selector::Any),
        (0u32..4).prop_map(Selector::AnyK),
        Just(Selector::AnyShortest),
        Just(Selector::AllShortest),
        (0u32..4).prop_map(Selector::ShortestK),
        (0u32..4).prop_map(Selector::ShortestKGroups),
        Just(Selector::AnyCheapest),
        Just(Selector::AllCheapest),
        (0u32..4).prop_map(Selector::CheapestK),
    ]
}

fn check_spec(g: &G, start: i64, spec: &PathSpec<'_>, rows: &[PathRow]) -> Result<(), TestCaseError> {
    if let Selector::AnyK(0) | Selector::ShortestK(0) | Selector::ShortestKGroups(0) | Selector::CheapestK(0) =
        spec.selector
    {
        prop_assert!(rows.is_empty());
        return Ok(());
    }
    let max_brute = if spec.max == UNBOUNDED { 64 } else { spec.max };
    let cands: Vec<P> = brute(g, start, max_brute, spec.mode, spec.edge_keys)
        .into_iter()
        .filter(|(_, e)| e.len() as u32 >= spec.min && e.len() as u32 <= spec.max)
        .filter(|(v, _)| spec.target.is_none_or(|t| *v.last().unwrap() == t))
        .collect();
    let cset: BTreeSet<P> = cands.iter().cloned().collect();
    let cost = |e: &[usize]| if spec.weights.is_some() { g.cost(e) } else { e.len() as f64 };
    // every row is a valid, distinct candidate with consistent metadata
    let mut seen = BTreeSet::new();
    for r in rows {
        let p = (r.verts.clone(), r.edges.clone());
        prop_assert!(cset.contains(&p), "row not a candidate: {:?}", r);
        prop_assert!(seen.insert(p), "duplicate row {:?}", r);
        prop_assert_eq!(r.len as usize, r.edges.len());
        prop_assert_eq!(r.dst, *r.verts.last().unwrap());
        prop_assert_eq!(r.cost, cost(&r.edges));
    }
    let mut by: BTreeMap<i64, Vec<&P>> = BTreeMap::new();
    for c in &cands {
        by.entry(*c.0.last().unwrap()).or_default().push(c);
    }
    let mut got: BTreeMap<i64, Vec<&PathRow>> = BTreeMap::new();
    for r in rows {
        got.entry(r.dst).or_default().push(r);
    }
    let all_set = |want: Vec<&P>| -> BTreeSet<P> { want.into_iter().cloned().collect() };
    let got_set: BTreeSet<P> = rows.iter().map(|r| (r.verts.clone(), r.edges.clone())).collect();
    match spec.selector {
        Selector::All => prop_assert_eq!(got_set, cset),
        Selector::Any | Selector::AnyShortest => {
            for (d, c) in &by {
                let m = c.iter().map(|p| p.1.len()).min().unwrap();
                let gr = got.get(d).map(|v| v.as_slice()).unwrap_or(&[]);
                prop_assert_eq!(gr.len(), 1, "dst {}", d);
                prop_assert_eq!(gr[0].edges.len(), m);
            }
            prop_assert_eq!(got.len(), by.len());
        }
        Selector::AllShortest | Selector::ShortestKGroups(_) => {
            let k = match spec.selector {
                Selector::ShortestKGroups(k) => k as usize,
                _ => 1,
            };
            let mut want = vec![];
            for c in by.values() {
                let lens: BTreeSet<usize> = c.iter().map(|p| p.1.len()).collect();
                let keep: BTreeSet<usize> = lens.into_iter().take(k).collect();
                want.extend(c.iter().filter(|p| keep.contains(&p.1.len())).copied());
            }
            prop_assert_eq!(got_set, all_set(want));
        }
        Selector::AnyK(k) | Selector::ShortestK(k) => {
            for (d, c) in &by {
                let mut lens: Vec<usize> = c.iter().map(|p| p.1.len()).collect();
                lens.sort();
                lens.truncate(k as usize);
                let mut gl: Vec<usize> = got.get(d).map_or(vec![], |v| v.iter().map(|r| r.edges.len()).collect());
                gl.sort();
                prop_assert_eq!(gl, lens, "dst {}", d);
            }
        }
        Selector::AnyCheapest | Selector::AllCheapest | Selector::CheapestK(_) => {
            for (d, c) in &by {
                let mut keys: Vec<(u64, usize)> = c.iter().map(|p| (cost(&p.1) as u64, p.1.len())).collect();
                keys.sort();
                let gr: Vec<(u64, usize)> = {
                    let mut v: Vec<_> =
                        got.get(d).map_or(vec![], |v| v.iter().map(|r| (r.cost as u64, r.edges.len())).collect());
                    v.sort();
                    v
                };
                match spec.selector {
                    Selector::AnyCheapest => {
                        prop_assert_eq!(gr.len(), 1);
                        prop_assert_eq!(gr[0].0, keys[0].0);
                    }
                    Selector::CheapestK(k) => {
                        keys.truncate(k as usize);
                        prop_assert_eq!(gr, keys, "dst {}", d);
                    }
                    _ => {
                        let b = keys[0].0;
                        let want: BTreeSet<P> =
                            c.iter().filter(|p| cost(&p.1) as u64 == b).map(|p| (*p).clone()).collect();
                        let gs: BTreeSet<P> = got.get(d).map_or(BTreeSet::new(), |v| {
                            v.iter().map(|r| (r.verts.clone(), r.edges.clone())).collect()
                        });
                        prop_assert_eq!(gs, want, "dst {}", d);
                    }
                }
            }
            prop_assert_eq!(got.len(), by.len());
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn paths_match_brute_force(g in graph_strategy(), start in (0i64..6).prop_map(|x| x * 3),
                               target in prop::option::of((0i64..6).prop_map(|x| x * 3)),
                               mode in mode_strategy(), sel in selector_strategy(),
                               min in 0u32..3, span in prop::option::of(0u32..4), weighted in any::<bool>()) {
        let csr = g.csr();
        let max = match span { Some(s) => min + s, None => UNBOUNDED };
        // WALK + unbounded is only brute-forceable for selectors whose answers are short
        if mode == PathMode::Walk && max == UNBOUNDED
            && !matches!(sel, Selector::Any | Selector::AnyShortest | Selector::AllShortest | Selector::AnyCheapest)
        {
            if sel == Selector::All {
                let spec = PathSpec { min, max, mode, selector: sel, target, weights: None, edge_keys: None, limit: 1000 };
                prop_assert!(matches!(csr.paths(start, &spec), Err(PathError::Unsupported(_))));
            }
            return Ok(());
        }
        let spec = PathSpec {
            min, max, mode, selector: sel, target,
            weights: if weighted { Some(&g.weights) } else { None },
            edge_keys: None, limit: 1_000_000,
        };
        if mode == PathMode::Walk && max == UNBOUNDED {
            // compare with a bound long enough for these selectors (checked by brute force elsewhere)
            let n = g.nodes().len() as u32;
            let bounded = PathSpec { max: min + 2 * n + 2, ..spec.clone() };
            let (r1, r2) = (csr.paths(start, &spec), csr.paths(start, &bounded));
            match (r1, r2) {
                (Ok(a), Ok(b)) => {
                    let key = |r: &PathRow| (r.dst, r.len, r.cost as u64);
                    let ka: BTreeSet<_> = a.iter().map(key).collect();
                    let kb: BTreeSet<_> = b.iter().map(key).collect();
                    if sel == Selector::AnyCheapest {
                        let c = |s: &BTreeSet<(i64, u32, u64)>| s.iter().map(|x| (x.0, x.2)).collect::<BTreeSet<_>>();
                        prop_assert_eq!(c(&ka), c(&kb));
                    } else {
                        prop_assert_eq!(ka, kb);
                    }
                }
                (Err(PathError::LimitExceeded(_)), _) => {}
                (a, b) => prop_assert!(false, "{:?} vs {:?}", a, b),
            }
            return Ok(());
        }
        let rows = csr.paths(start, &spec);
        match rows {
            Ok(rows) => check_spec(&g, start, &spec, &rows)?,
            // AllCheapest walks with zero-weight cycles and no bound are infinite
            Err(PathError::LimitExceeded(_)) if mode == PathMode::Walk && max == UNBOUNDED => {}
            Err(e) => prop_assert!(false, "error {:?}", e),
        }
    }

    #[test]
    fn trail_with_edge_keys_matches_undirected(g in graph_strategy(), start in (0i64..6).prop_map(|x| x * 3),
                                               min in 0u32..3, sel in selector_strategy()) {
        // undirected graph fed as two directed edges per edge with a shared key
        let mut edges = vec![];
        let mut keys = vec![];
        for (i, &(a, b)) in g.edges.iter().enumerate() {
            edges.push((a, b));
            keys.push(i as u32);
            if a != b {
                edges.push((b, a));
                keys.push(i as u32);
            }
        }
        let directed = Csr::from_edges(edges.clone());
        let und = Csr::from_edges_undirected(g.edges.clone());
        fn mk(min: u32, sel: Selector, k: Option<&[u32]>) -> PathSpec<'_> {
            PathSpec { min, max: UNBOUNDED, mode: PathMode::Trail,
                selector: sel, target: None, weights: None, edge_keys: k, limit: 1_000_000 }
        }
        let a = directed.paths(start, &mk(min, sel, Some(&keys))).unwrap();
        let b = und.paths(start, &mk(min, sel, None)).unwrap();
        // compare by vertex sequences mapped to keys
        let norm_a: BTreeSet<(Vec<i64>, Vec<u32>)> = a.iter().map(|r| (r.verts.clone(), r.edges.iter().map(|&e| keys[e]).collect())).collect();
        let norm_b: BTreeSet<(Vec<i64>, Vec<u32>)> = b.iter().map(|r| (r.verts.clone(), r.edges.iter().map(|&e| e as u32).collect())).collect();
        if matches!(sel, Selector::All | Selector::AllShortest | Selector::ShortestKGroups(_) | Selector::AllCheapest) {
            prop_assert_eq!(norm_a, norm_b);
        } else {
            prop_assert_eq!(a.len(), b.len());
        }
    }

    #[test]
    fn cheapest_matches_brute(g in graph_strategy(), a in (0i64..6).prop_map(|x| x*3), b in (0i64..6).prop_map(|x| x*3)) {
        let csr = g.csr();
        let walks = brute(&g, a, 6, PathMode::Walk, None);
        let best = |t: i64| walks.iter().filter(|p| *p.0.last().unwrap() == t).map(|p| g.cost(&p.1)).fold(f64::INFINITY, f64::min);
        match csr.cheapest_path(a, b) {
            None => prop_assert!(best(b).is_infinite()),
            Some(p) => {
                prop_assert_eq!(p.cost, best(b));
                prop_assert_eq!(p.cost, g.cost(&p.edges));
                prop_assert_eq!(p.vertices[0], a);
                prop_assert_eq!(*p.vertices.last().unwrap(), b);
            }
        }
        let from = csr.cheapest_paths_from(a, f64::INFINITY);
        prop_assert!(from.windows(2).all(|w| w[0].1 <= w[1].1));
        for (v, c) in &from { prop_assert_eq!(*c, best(*v)); }
        let reach: BTreeSet<i64> = walks.iter().map(|p| *p.0.last().unwrap()).collect();
        prop_assert_eq!(from.iter().map(|x| x.0).collect::<BTreeSet<_>>(), reach);
        for p in csr.cheapest_paths_from_with_paths(a, 3.0) {
            prop_assert!(p.cost <= 3.0);
            prop_assert_eq!(p.cost, g.cost(&p.edges));
        }
    }

    #[test]
    fn k_shortest_match_brute(g in graph_strategy(), a in (0i64..6).prop_map(|x| x*3), b in (0i64..6).prop_map(|x| x*3),
                              k in 1usize..5, weighted in any::<bool>()) {
        // positive weights so that walks with cost <= 6 have len <= 6
        let g = G { weights: g.weights.iter().map(|w| w + 1.0).collect(), ..g };
        let csr = g.csr();
        let cost = |e: &[usize]| if weighted { g.cost(e) } else { e.len() as f64 };
        // Yen vs brute acyclic paths
        let acyc: Vec<f64> = { let mut v: Vec<f64> = brute(&g, a, 64, PathMode::Acyclic, None).into_iter()
            .filter(|p| *p.0.last().unwrap() == b).map(|p| cost(&p.1)).collect(); v.sort_by(f64::total_cmp); v.truncate(k); v };
        let yen = csr.k_shortest_paths(a, b, k, weighted);
        prop_assert_eq!(yen.iter().map(|p| p.cost).collect::<Vec<_>>(), acyc);
        let mut seen = BTreeSet::new();
        for p in &yen {
            prop_assert!(seen.insert(p.edges.clone()));
            prop_assert!(mode_ok(PathMode::Acyclic, &p.vertices, &p.edges, None));
            prop_assert_eq!(p.cost, cost(&p.edges));
        }
        // k shortest walks vs brute walks (len <= 6 covers cost <= 6)
        let ksw = csr.k_shortest_walks(a, b, k, weighted);
        let mut wc: Vec<f64> = brute(&g, a, 6, PathMode::Walk, None).into_iter()
            .filter(|p| *p.0.last().unwrap() == b).map(|p| cost(&p.1)).collect();
        wc.sort_by(f64::total_cmp);
        let got: Vec<f64> = ksw.iter().map(|p| p.cost).collect();
        for (i, c) in got.iter().enumerate() {
            if *c <= 6.0 { prop_assert_eq!(*c, wc[i]); }
        }
        if got.len() < k { prop_assert!(wc.iter().all(|&c| c > 6.0) || wc.len() == got.len()); }
    }

    #[test]
    fn all_shortest_match_brute(g in graph_strategy(), a in (0i64..6).prop_map(|x| x*3), b in (0i64..6).prop_map(|x| x*3),
                                min in 0u32..3, span in 0u32..4) {
        let csr = g.csr();
        let max = min + span;
        let c: Vec<P> = brute(&g, a, max, PathMode::Walk, None).into_iter()
            .filter(|p| p.1.len() as u32 >= min).collect();
        let to_b: Vec<&P> = c.iter().filter(|p| *p.0.last().unwrap() == b).collect();
        let m = to_b.iter().map(|p| p.1.len()).min();
        let want: BTreeSet<P> = to_b.iter().filter(|p| Some(p.1.len()) == m).map(|p| (*p).clone()).collect();
        let it = csr.all_shortest_walks(a, b, min, max);
        prop_assert_eq!(it.len().map(|x| x as usize), m);
        prop_assert_eq!(it.total() as usize, want.len());
        let got: Vec<P> = csr.all_shortest_walks(a, b, min, max).collect();
        prop_assert_eq!(got.len(), want.len());
        prop_assert_eq!(got.into_iter().collect::<BTreeSet<_>>(), want);
        prop_assert_eq!(csr.all_shortest_walks(a, b, min, max).take(1).count(), m.map_or(0, |_| 1));
        // single source
        let mut wantall = BTreeSet::new();
        let mut by: BTreeMap<i64, usize> = BTreeMap::new();
        for p in &c { let e = by.entry(*p.0.last().unwrap()).or_insert(usize::MAX); *e = (*e).min(p.1.len()); }
        for p in &c { if by[p.0.last().unwrap()] == p.1.len() { wantall.insert((*p.0.last().unwrap(), p.0.clone(), p.1.clone())); } }
        let gotall: Vec<(i64, Vec<i64>, Vec<usize>)> = csr.all_shortest_walks_from(a, min, max).collect();
        prop_assert_eq!(gotall.len(), wantall.len());
        prop_assert_eq!(gotall.into_iter().collect::<BTreeSet<_>>(), wantall);
    }

    #[test]
    fn enumerate_limit_and_errors(g in graph_strategy(), a in (0i64..6).prop_map(|x| x*3), lim in 0usize..5) {
        let csr = g.csr();
        let q = PathQuery::new(PathMode::Trail).limit(lim);
        let n = csr.enumerate_paths(a, &q).unwrap().count();
        let all = csr.enumerate_paths(a, &PathQuery::new(PathMode::Trail)).unwrap().count();
        prop_assert_eq!(n, lim.min(all));
        prop_assert!(csr.enumerate_paths(a, &PathQuery::new(PathMode::Walk)).is_err());
        let spec = PathSpec { min: 0, max: UNBOUNDED, mode: PathMode::Trail, selector: Selector::All,
            target: None, weights: None, edge_keys: None, limit: lim };
        match csr.paths(a, &spec) {
            Ok(r) => prop_assert!(r.len() <= lim && r.len() == all),
            Err(PathError::LimitExceeded(l)) => { prop_assert_eq!(l, lim); prop_assert!(all > lim); }
            Err(e) => prop_assert!(false, "{:?}", e),
        }
    }
}

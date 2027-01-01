//! Hand-made examples for the phase 2 path APIs.
use pgq_csr::*;

/// 1->2 (1), 1->3 (5), 2->3 (1), 2->4 (1), 3->4 (1), 4->1 (1)
fn g() -> Csr {
    Csr::from_edges(vec![(1, 2), (1, 3), (2, 3), (2, 4), (3, 4), (4, 1)])
        .with_weights(vec![1.0, 5.0, 1.0, 1.0, 1.0, 1.0])
        .unwrap()
}

fn spec(mode: PathMode, selector: Selector, min: u32, max: u32) -> PathSpec<'static> {
    PathSpec { min, max, mode, selector, target: None, weights: None, edge_keys: None, limit: 1000 }
}

#[test]
fn weight_errors() {
    let e = Csr::from_edges(vec![(1, 2), (2, 3)]);
    assert!(matches!(e.clone().with_weights(vec![1.0]), Err(CsrError::WeightCount { .. })));
    assert!(e.clone().with_weights(vec![1.0, -1.0]).is_err());
    assert!(e.clone().with_weights(vec![1.0, f64::NAN]).is_err());
    assert!(e.with_weights(vec![0.0, 2.0]).is_ok());
}

#[test]
fn dijkstra() {
    let g = g();
    let p = g.cheapest_path(1, 3).unwrap();
    assert_eq!(p.cost, 2.0);
    assert_eq!(p.vertices, vec![1, 2, 3]);
    assert_eq!(p.edges, vec![0, 2]);
    assert_eq!(g.cheapest_path(1, 1).unwrap().cost, 0.0);
    assert!(g.cheapest_path(1, 99).is_none());
    let mut all = g.cheapest_paths_from(1, f64::INFINITY);
    all.sort_by_key(|a| a.0);
    assert_eq!(all, vec![(1, 0.0), (2, 1.0), (3, 2.0), (4, 2.0)]);
    let near = g.cheapest_paths_from(1, 1.0);
    assert_eq!(near.len(), 2);
}

#[test]
fn yen_and_walks() {
    let g = g();
    let ks = g.k_shortest_paths(1, 4, 10, true);
    let got: Vec<(f64, Vec<i64>)> = ks.iter().map(|p| (p.cost, p.vertices.clone())).collect();
    assert_eq!(got, vec![(2.0, vec![1, 2, 4]), (3.0, vec![1, 2, 3, 4]), (6.0, vec![1, 3, 4])]);
    // walks may go around the 1-2-4-1 cycle
    let kw = g.k_shortest_walks(1, 4, 4, true);
    let costs: Vec<f64> = kw.iter().map(|p| p.cost).collect();
    assert_eq!(costs, vec![2.0, 3.0, 5.0, 6.0]);
}

#[test]
fn all_shortest_count_and_iter() {
    // two layers of width 3: 3*3 shortest walks from 0 to 9
    let mut e = vec![];
    for a in 1..=3 {
        e.push((0, a));
        for b in 4..=6 {
            e.push((a, b));
        }
    }
    for b in 4..=6 {
        e.push((b, 9));
    }
    let g = Csr::from_edges(e);
    let it = g.all_shortest_walks(0, 9, 0, UNBOUNDED);
    assert_eq!(it.total(), 9);
    assert_eq!(it.len(), Some(3));
    assert_eq!(g.all_shortest_walks(0, 9, 0, UNBOUNDED).take(4).count(), 4);
    assert_eq!(g.all_shortest_walks(0, 9, 0, 2).count(), 0);
}

#[test]
fn trail_acyclic_simple() {
    let g = g();
    let rows = |m| g.paths(1, &PathSpec { target: Some(1), ..spec(m, Selector::All, 1, UNBOUNDED) }).unwrap().len();
    // closed paths 1..1: 1-2-4-1, 1-3-4-1, 1-2-3-4-1
    assert_eq!(rows(PathMode::Simple), 3);
    assert_eq!(rows(PathMode::Trail), 3);
    assert_eq!(rows(PathMode::Acyclic), 0);
    // all acyclic paths from 1
    let a = g.paths(1, &spec(PathMode::Acyclic, Selector::All, 0, UNBOUNDED)).unwrap();
    assert_eq!(a.len(), 7);
}

#[test]
fn acyclic_enumeration_exact() {
    let g = g();
    let mut v: Vec<Vec<i64>> =
        g.enumerate_paths(1, &PathQuery::new(PathMode::Acyclic)).unwrap().map(|(v, _)| v).collect();
    v.sort();
    let want: Vec<Vec<i64>> =
        vec![vec![1], vec![1, 2], vec![1, 2, 3], vec![1, 2, 3, 4], vec![1, 2, 4], vec![1, 3], vec![1, 3, 4]];
    assert_eq!(v, want);
}

#[test]
fn limits_and_unsupported() {
    let g = g();
    let e = g.paths(1, &PathSpec { limit: 3, ..spec(PathMode::Trail, Selector::All, 0, UNBOUNDED) });
    assert!(matches!(e, Err(PathError::LimitExceeded(3))));
    let e = g.paths(1, &spec(PathMode::Walk, Selector::All, 0, UNBOUNDED));
    assert!(matches!(e, Err(PathError::Unsupported(_))));
    // walk K selectors terminate when unbounded
    let r = g
        .paths(1, &PathSpec { target: Some(4), ..spec(PathMode::Walk, Selector::ShortestK(3), 0, UNBOUNDED) })
        .unwrap();
    let lens: Vec<u32> = r.iter().map(|r| r.len).collect();
    assert_eq!(lens.len(), 3);
    assert_eq!(lens.iter().min(), Some(&2));
    // zero-cost cycle: bounded ALL CHEAPEST is finite, unbounded is LimitExceeded
    let z = Csr::from_edges(vec![(1, 1), (1, 2)]).with_weights(vec![0.0, 1.0]).unwrap();
    let w = vec![0.0, 1.0];
    let s = PathSpec { weights: Some(&w), target: Some(2), ..spec(PathMode::Walk, Selector::AllCheapest, 1, 4) };
    assert_eq!(z.paths(1, &s).unwrap().len(), 4);
    let s = PathSpec { max: UNBOUNDED, ..s };
    assert!(matches!(z.paths(1, &s), Err(PathError::LimitExceeded(_))));
}

#[test]
fn cheapest_selectors() {
    let g = g();
    let w = vec![1.0, 5.0, 1.0, 1.0, 1.0, 1.0];
    let s = PathSpec {
        weights: Some(&w),
        target: Some(4),
        ..spec(PathMode::Acyclic, Selector::CheapestK(3), 0, UNBOUNDED)
    };
    let r = g.paths(1, &s).unwrap();
    let c: Vec<f64> = r.iter().map(|r| r.cost).collect();
    let mut c2 = c.clone();
    c2.sort_by(f64::total_cmp);
    assert_eq!(c2, vec![2.0, 3.0, 6.0]);
    let s = PathSpec { selector: Selector::AnyCheapest, ..s };
    assert_eq!(g.paths(1, &s).unwrap()[0].vertices_len(), 3);
}

trait VL {
    fn vertices_len(&self) -> usize;
}
impl VL for PathRow {
    fn vertices_len(&self) -> usize {
        self.verts.len()
    }
}

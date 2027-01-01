//! # pgq-csr
//!
//! Pure-Rust compressed sparse row (CSR) adjacency with external-id remapping,
//! plus the graph traversals SQLitePGQ needs for `ANY SHORTEST` and long
//! quantifiers:
//!
//! * [`Csr::bfs`] – single-source BFS with `min..=max` depth bounds
//!   (shortest-distance semantics: every vertex is reported once, at its BFS
//!   distance).
//! * [`Csr::bfs_multi`] – multi-source BFS, bit-parallel over batches of 64
//!   sources (MS-BFS, as used by DuckPGQ). Returns `(source, vertex, depth)`.
//! * [`Csr::bfs_walk`] – level-set expansion: every `(vertex, k)` such that a
//!   *walk* of exactly `k` edges reaches the vertex, `min <= k <= max`. This is
//!   exactly what a recursive CTE with `UNION` over `(node, depth)` computes.
//! * [`Csr::shortest_path`] / [`Csr::shortest_path_with_edges`] – unweighted
//!   shortest path as a vertex list (and the input-edge ordinals used).
//!
//! External vertex ids are arbitrary `i64` values (typically SQLite rowids or
//! key columns). They are remapped to dense `u32` indices internally.
//!
//! Unknown start vertices (ids that appear neither in the edges nor in the
//! explicit vertex list) produce empty results.
//!
//! For repeated traversals (e.g. one BFS per row in a table-valued function)
//! create a [`Searcher`] once with [`Csr::searcher`] and reuse it: it keeps
//! scratch buffers and resets them in O(1) using generation stamps.
//!
//! ## Modules
//!
//! `csr` (adjacency), `searcher` (reusable traversal state), `weighted`
//! (Dijkstra), `dag` (all-shortest-path DAG), `labels` (label-setting search
//! for selectors), `paths` (path enumeration), `spec` (path specifications),
//! `error`, `hash`.

mod csr;
mod dag;
mod error;
mod hash;
mod labels;
mod paths;
mod searcher;
mod spec;
mod weighted;

pub use csr::{Csr, UNBOUNDED};
pub use dag::{AllShortest, AllShortestFrom};
pub use error::CsrError;
pub use paths::{PathIter, PathMode, PathQuery};
pub use searcher::Searcher;
pub use spec::{PathError, PathRow, PathSpec, Selector};
pub use weighted::WeightedPath;

pub(crate) use csr::NONE;
pub(crate) use hash::FxMap;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Csr {
        // 10 -> 20 -> 30 -> 40, 10 -> 30, 40 -> 10 (cycle), 50 isolated
        Csr::from_nodes_and_edges(
            [50],
            [(10, 20), (20, 30), (30, 40), (10, 30), (40, 10)],
        )
    }

    #[test]
    fn remap_and_neighbors() {
        let g = sample();
        assert_eq!(g.num_nodes(), 5);
        assert_eq!(g.num_edges(), 5);
        assert_eq!(g.node_ids(), &[10, 20, 30, 40, 50]);
        let mut n: Vec<i64> = g.neighbors(10).collect();
        n.sort();
        assert_eq!(n, vec![20, 30]);
        assert_eq!(g.out_degree(50), 0);
        assert_eq!(g.neighbors(999).count(), 0);
        assert!(g.contains(50) && !g.contains(999));
    }

    #[test]
    fn bfs_bounds() {
        let g = sample();
        let mut r = g.bfs(10, 0, UNBOUNDED);
        r.sort();
        assert_eq!(r, vec![(10, 0), (20, 1), (30, 1), (40, 2)]);
        let mut r = g.bfs(10, 1, 1);
        r.sort();
        assert_eq!(r, vec![(20, 1), (30, 1)]);
        assert_eq!(g.bfs(10, 2, 5), vec![(40, 2)]);
        assert_eq!(g.bfs(50, 0, 3), vec![(50, 0)]);
        assert!(g.bfs(50, 1, 3).is_empty());
        assert!(g.bfs(999, 0, 3).is_empty());
        assert!(g.bfs(10, 3, 2).is_empty());
    }

    #[test]
    fn walk_semantics() {
        let g = sample();
        let mut r = g.bfs_walk(10, 1, 4);
        r.sort_by_key(|&(v, d)| (d, v));
        // depth1: 20,30  depth2: 30,40  depth3: 40,10  depth4: 10,20,30
        assert_eq!(
            r,
            vec![(20, 1), (30, 1), (30, 2), (40, 2), (10, 3), (40, 3), (10, 4), (20, 4), (30, 4)]
        );
    }

    #[test]
    fn shortest_walks_duckpgq() {
        // a=1 -> b=2 -> a, a -> c=3
        let g = Csr::from_edges([(1, 2), (2, 1), (1, 3)]);
        let mut r = g.shortest_walks(1, 1, UNBOUNDED);
        r.sort();
        assert_eq!(r, vec![(1, 2), (2, 1), (3, 1)]);
        let mut r = g.shortest_walks(1, 2, 3);
        r.sort();
        assert_eq!(r, vec![(1, 2), (2, 3), (3, 3)]);
        assert_eq!(g.shortest_walks(3, 1, UNBOUNDED), vec![]);
        assert_eq!(g.shortest_walks(3, 0, UNBOUNDED), vec![(3, 0)]);
        assert_eq!(
            g.shortest_walk_path(1, 3, 2, UNBOUNDED),
            Some((vec![1, 2, 1, 3], vec![0, 1, 2]))
        );
        assert_eq!(g.shortest_walk_path(1, 1, 1, 5), Some((vec![1, 2, 1], vec![0, 1])));
        assert_eq!(g.shortest_walk_path(1, 1, 0, 5), Some((vec![1], vec![])));
        assert_eq!(g.shortest_walk_path(1, 3, 2, 2), None);
        // sparse state map path (n * (min+1) > limit)
        let mut s = g.searcher();
        let mut r = s.shortest_walks(1, 10, UNBOUNDED);
        r.sort();
        assert_eq!(r, vec![(1, 10), (2, 11), (3, 11)]);
    }

    #[test]
    fn shortest_paths() {
        let g = sample();
        assert_eq!(g.shortest_path(10, 40), Some(vec![10, 30, 40]));
        assert_eq!(g.shortest_path(40, 20), Some(vec![40, 10, 20]));
        assert_eq!(g.shortest_path(10, 10), Some(vec![10]));
        assert_eq!(g.shortest_path(10, 50), None);
        assert_eq!(g.shortest_path(10, 999), None);
        let (v, e) = g.shortest_path_with_edges(10, 40).unwrap();
        assert_eq!(v, vec![10, 30, 40]);
        assert_eq!(e, vec![3, 2]);
        assert_eq!(g.distance(20, 10), Some(3));
    }

    #[test]
    fn undirected_and_reverse() {
        let g = Csr::from_edges_undirected([(1, 2), (2, 3), (3, 3)]);
        assert_eq!(g.num_edges(), 5);
        assert_eq!(g.shortest_path(3, 1), Some(vec![3, 2, 1]));
        let d = Csr::from_edges([(1, 2), (2, 3)]);
        let r = d.reverse();
        assert_eq!(r.shortest_path(3, 1), Some(vec![3, 2, 1]));
        assert_eq!(r.shortest_path_with_edges(3, 1).unwrap().1, vec![1, 0]);
        assert_eq!(d.shortest_path(3, 1), None);
    }

    #[test]
    fn multi_source() {
        let g = sample();
        let mut r = g.bfs_multi(&[10, 40, 10, 999], 1, 2);
        r.sort();
        assert_eq!(
            r,
            vec![
                (10, 20, 1),
                (10, 30, 1),
                (10, 40, 2),
                (40, 10, 1),
                (40, 20, 2),
                (40, 30, 2)
            ]
        );
    }

    #[test]
    fn multi_source_many_batches() {
        let edges: Vec<(i64, i64)> = (0..200).map(|i| (i, (i + 1) % 200)).collect();
        let g = Csr::from_edges(edges);
        let starts: Vec<i64> = (0..200).collect();
        let r = g.bfs_multi(&starts, 3, 3);
        assert_eq!(r.len(), 200);
        assert!(r.iter().all(|&(s, v, d)| d == 3 && v == (s + 3) % 200));
    }

    #[test]
    fn empty_graph() {
        let g = Csr::from_edges(std::iter::empty());
        assert_eq!(g.num_nodes(), 0);
        assert!(g.bfs(1, 0, 1).is_empty());
        assert!(g.bfs_multi(&[1], 0, 1).is_empty());
        assert_eq!(g.shortest_path(1, 1), None);
    }
}

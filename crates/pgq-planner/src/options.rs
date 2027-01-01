//! Planner options: which engine evaluates quantified (variable-length) edges.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// CTE for bounded quantifiers up to `cte_max_hops`, CSR otherwise.
    Auto,
    /// Always `WITH RECURSIVE`.
    Cte,
    /// Always the native `pgq_bfs` CSR operator.
    Csr,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub engine: Engine,
    /// With [`Engine::Auto`], bounded quantifiers with an upper bound `<=` this use the CTE.
    pub cte_max_hops: u32,
    /// Maximum number of `UNION ALL` branches (table combinations).
    pub max_combinations: usize,
    /// Evaluate CSR traversals in key space when the destination vertex is
    /// only used through its rowid key (skips the join back to its table).
    pub keyspace: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { engine: Engine::Auto, cte_max_hops: 3, max_combinations: 256, keyspace: true }
    }
}

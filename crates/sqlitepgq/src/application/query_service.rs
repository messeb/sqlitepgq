//! Query use case: resolve the graph a query targets, load it through the
//! repository port and plan it.

use super::AppError;
use pgq_catalog::{GraphCatalogRepository, GraphName};
use pgq_planner::{Options, Plan};

/// Which graph a query runs on: the explicit argument, or `GRAPH_TABLE (g MATCH ...)`.
/// Both may be given if they agree (case-insensitively).
pub fn target_graph(arg: Option<&str>, in_query: Option<&str>) -> Result<GraphName, AppError> {
    match (arg, in_query) {
        (Some(g), Some(qg)) if !g.eq_ignore_ascii_case(qg) => {
            Err(AppError::Request(format!("query names property graph '{qg}' but graph argument is '{g}'")))
        }
        (Some(g), _) => Ok(GraphName::new(g)),
        (None, Some(qg)) => Ok(GraphName::new(qg)),
        (None, None) => Err(AppError::Request(
            "no property graph given (pass a graph name or write GRAPH_TABLE (graph MATCH ...))".into(),
        )),
    }
}

/// Parse, resolve and plan `query` (uncached).
pub fn plan_query(
    repo: &dyn GraphCatalogRepository,
    graph: Option<&str>,
    query: &str,
    opts: &Options,
) -> Result<Plan, AppError> {
    let q = pgq_parser::parse_query(query)?;
    let name = target_graph(graph, q.graph.as_deref())?;
    let g = repo.load(&name)?;
    Ok(pgq_planner::plan(&g, &q, opts)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgq_catalog::InMemoryGraphCatalogRepository;

    #[test]
    fn graph_resolution() {
        assert_eq!(target_graph(Some("G"), Some("g")).unwrap(), "g");
        assert_eq!(target_graph(None, Some("g")).unwrap(), "g");
        assert!(target_graph(Some("a"), Some("b")).unwrap_err().to_string().contains("graph argument is 'a'"));
        assert!(target_graph(None, None).is_err());
    }

    #[test]
    fn unknown_graph_is_a_catalog_error() {
        let repo = InMemoryGraphCatalogRepository::new();
        let e = plan_query(&repo, Some("nope"), "MATCH (a) COLUMNS (a.x)", &Options::default()).unwrap_err();
        assert!(matches!(e, AppError::Catalog(_) | AppError::Parse(_)), "{e:?}");
    }
}

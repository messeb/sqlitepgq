//! The planner works on the Graph Catalog model from `pgq-catalog`
//! (re-exported here so existing `pgq_planner::catalog::*` paths keep working).

pub use crate::sql::{qi, qs, qtable};
pub use pgq_catalog::model::*;
pub use pgq_catalog::names::*;

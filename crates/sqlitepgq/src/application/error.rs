//! Errors of the application layer: a domain error from one of the contexts.

use pgq_catalog::CatalogError;
use pgq_parser::ParseError;
use pgq_planner::PlanError;
use std::fmt;

#[derive(Debug)]
pub enum AppError {
    Parse(ParseError),
    Catalog(CatalogError),
    Plan(PlanError),
    /// A request that is invalid at the use-case level (e.g. conflicting graph names).
    Request(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Parse(e) => e.fmt(f),
            AppError::Catalog(e) => e.fmt(f),
            AppError::Plan(e) => e.fmt(f),
            AppError::Request(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for AppError {}

impl From<ParseError> for AppError {
    fn from(e: ParseError) -> Self {
        AppError::Parse(e)
    }
}
impl From<CatalogError> for AppError {
    fn from(e: CatalogError) -> Self {
        AppError::Catalog(e)
    }
}
impl From<PlanError> for AppError {
    fn from(e: PlanError) -> Self {
        AppError::Plan(e)
    }
}
impl From<AppError> for String {
    fn from(e: AppError) -> String {
        e.to_string()
    }
}

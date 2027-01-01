//! Errors of the Traversal context.

/// Errors from fallible CSR operations.
#[derive(Clone, Debug, PartialEq)]
pub enum CsrError {
    /// `with_weights` got a different number of weights than input edges.
    WeightCount { expected: usize, got: usize },
    /// A weight is negative, NaN or infinite.
    InvalidWeight { edge: usize, value: f64 },
    /// `PathMode::Walk` enumeration needs a finite `max_len`.
    UnboundedWalk,
}

impl std::fmt::Display for CsrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CsrError::WeightCount { expected, got } => {
                write!(f, "expected {expected} edge weights, got {got}")
            }
            CsrError::InvalidWeight { edge, value } => write!(
                f,
                "edge {edge} has weight {value}; weights must be finite and >= 0"
            ),
            CsrError::UnboundedWalk => {
                write!(f, "WALK path enumeration needs a finite upper length bound")
            }
        }
    }
}

impl std::error::Error for CsrError {}

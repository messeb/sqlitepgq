//! The quantifier engine setting (`auto` / `cte` / `csr`) as text.

use pgq_planner::Engine;

pub fn engine_name(e: Engine) -> &'static str {
    match e {
        Engine::Auto => "auto",
        Engine::Cte => "cte",
        Engine::Csr => "csr",
    }
}

pub fn parse_engine(s: &str) -> Result<Engine, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(Engine::Auto),
        "cte" => Ok(Engine::Cte),
        "csr" => Ok(Engine::Csr),
        other => Err(format!("unknown engine '{other}' (expected auto, cte or csr)")),
    }
}

/// Default engine for new connections: `SQLITEPGQ_ENGINE=auto|cte|csr`, else auto.
pub fn default_engine() -> Engine {
    std::env::var("SQLITEPGQ_ENGINE").ok().and_then(|v| parse_engine(&v).ok()).unwrap_or(Engine::Auto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for e in [Engine::Auto, Engine::Cte, Engine::Csr] {
            assert_eq!(parse_engine(engine_name(e)).unwrap(), e);
        }
        assert_eq!(parse_engine(" CSR ").unwrap(), Engine::Csr);
        assert_eq!(parse_engine("x").unwrap_err(), "unknown engine 'x' (expected auto, cte or csr)");
    }
}

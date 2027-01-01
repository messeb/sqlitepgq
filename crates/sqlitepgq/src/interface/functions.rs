//! Scalar SQL functions (interface layer): argument decoding, use-case calls,
//! and translation of results and errors into SQLite values.

use super::ffi::{guard, text_arg, user_err};
use crate::application::{engine_name, parse_engine};
use crate::catalog;
use crate::infrastructure::{host_event_bus, ConnState};
use crate::VERSION;
use rusqlite::functions::Context;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Result};
use std::sync::Arc;

/// Collect a JSON array argument (or a scalar) into `out`.
fn splice_json(v: ValueRef, out: &mut Vec<serde_json::Value>) -> Result<()> {
    match v {
        ValueRef::Null => {}
        ValueRef::Integer(i) => out.push(i.into()),
        ValueRef::Real(f) => out.push(serde_json::json!(f)),
        ValueRef::Text(t) => {
            let s = std::str::from_utf8(t).map_err(|e| user_err(e.to_string()))?;
            if s.trim_start().starts_with('[') {
                let arr: Vec<serde_json::Value> = serde_json::from_str(s).map_err(|e| user_err(e.to_string()))?;
                out.extend(arr);
            } else {
                out.push(s.into());
            }
        }
        ValueRef::Blob(_) => return Err(user_err("pgq_path: blob arguments are not supported")),
    }
    Ok(())
}

fn json_arr(ctx: &Context, i: usize) -> Result<Vec<serde_json::Value>> {
    let mut v = Vec::new();
    splice_json(ctx.get_raw(i), &mut v)?;
    Ok(v)
}

/// JSON subtype ('J'), so `json_object`/`json_array` embed values without re-parsing.
const JSON_SUBTYPE: Option<std::os::raw::c_uint> = Some(74);

/// Register the scalar functions on `conn`; all closures share `st`.
pub fn register(conn: &Connection, st: &Arc<ConnState>) -> Result<()> {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    let det_json = det | FunctionFlags::SQLITE_RESULT_SUBTYPE;
    // functions that return JSON_SUBTYPE must say so, or strict SQLite builds raise "misuse"
    let json = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_RESULT_SUBTYPE;
    let direct = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY;

    conn.create_scalar_function("pgq_version", 0, det, |_| guard("pgq_version", || Ok(VERSION.to_string())))?;

    {
        let st = st.clone();
        conn.create_scalar_function("pgq_create_graph", 1, direct, move |ctx| {
            guard("pgq_create_graph", || {
                let ddl = text_arg(ctx, 0, "pgq_create_graph: DDL")?;
                let conn = unsafe { ctx.get_connection()? };
                catalog::execute_ddl_with(&conn, &ddl, &host_event_bus(&st)).map_err(user_err)
            })
        })?;
    }

    for n in [1, 2] {
        let st = st.clone();
        conn.create_scalar_function("pgq_drop_graph", n, direct, move |ctx| {
            guard("pgq_drop_graph", || {
                let arg = text_arg(ctx, 0, "pgq_drop_graph: name")?;
                let if_exists = ctx.len() > 1 && ctx.get::<bool>(1)?;
                let conn = unsafe { ctx.get_connection()? };
                let t = arg.trim_start();
                let events = host_event_bus(&st);
                if t.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case("drop")) && t.trim_end().len() > 4
                {
                    catalog::execute_ddl_with(&conn, &arg, &events).map_err(user_err)
                } else {
                    catalog::drop_graph_with(&conn, arg.trim(), if_exists, &events).map_err(user_err)
                }
            })
        })?;
    }

    for n in [1, 2, 3] {
        let st = st.clone();
        conn.create_scalar_function("pgq_to_sql", n, FunctionFlags::SQLITE_UTF8, move |ctx| {
            guard("pgq_to_sql", || {
                let (graph, query) = if ctx.len() == 1 {
                    (None, text_arg(ctx, 0, "pgq_to_sql: query")?)
                } else {
                    (ctx.get::<Option<String>>(0)?, text_arg(ctx, 1, "pgq_to_sql: query")?)
                };
                let engine = if ctx.len() > 2 {
                    Some(parse_engine(&text_arg(ctx, 2, "engine")?).map_err(user_err)?)
                } else {
                    None
                };
                let conn = unsafe { ctx.get_connection()? };
                let p = st.plan(&conn, graph.as_deref(), &query, engine).map_err(user_err)?;
                Ok(p.plan.sql.clone())
            })
        })?;
    }

    conn.create_scalar_function("pgq_describe_graph", 1, json, |ctx| {
        guard("pgq_describe_graph", || {
            let name = text_arg(ctx, 0, "pgq_describe_graph: name")?;
            let conn = unsafe { ctx.get_connection()? };
            let g = catalog::load_graph(&conn, &name).map_err(user_err)?;
            Ok((serde_json::to_string(&g).map_err(|e| user_err(e.to_string()))?, JSON_SUBTYPE))
        })
    })?;

    {
        let st0 = st.clone();
        conn.create_scalar_function("pgq_engine", 0, FunctionFlags::SQLITE_UTF8, move |_| {
            guard("pgq_engine", || Ok(engine_name(st0.engine()).to_string()))
        })?;
        let st1 = st.clone();
        conn.create_scalar_function("pgq_engine", 1, direct, move |ctx| {
            guard("pgq_engine", || {
                let e = parse_engine(&text_arg(ctx, 0, "pgq_engine: engine")?).map_err(user_err)?;
                st1.set_engine(e);
                Ok(engine_name(e).to_string())
            })
        })?;
    }

    for n in [1, 2] {
        let st = st.clone();
        conn.create_scalar_function("pgq_config", n, direct, move |ctx| {
            guard("pgq_config", || {
                let key = text_arg(ctx, 0, "pgq_config: key")?.to_ascii_lowercase();
                let val: Option<rusqlite::types::Value> = if ctx.len() > 1 { Some(ctx.get(1)?) } else { None };
                use rusqlite::types::Value as V;
                match key.as_str() {
                    "engine" => {
                        if let Some(v) = val {
                            let s = match v {
                                V::Text(s) => s,
                                _ => return Err(user_err("pgq_config('engine', x): x must be auto, cte or csr")),
                            };
                            st.set_engine(parse_engine(&s).map_err(user_err)?);
                        }
                        Ok(V::Text(engine_name(st.engine()).into()))
                    }
                    "max_paths" => {
                        if let Some(v) = val {
                            match v {
                                V::Integer(n) if n > 0 => st.set_max_paths(n as u64),
                                _ => return Err(user_err("pgq_config('max_paths', n): n must be a positive integer")),
                            }
                        }
                        Ok(V::Integer(st.max_paths() as i64))
                    }
                    other => Err(user_err(format!("pgq_config: unknown key '{other}' (expected engine, max_paths)"))),
                }
            })
        })?;
    }

    {
        let st0 = st.clone();
        conn.create_scalar_function("pgq_cache_stats", 0, json, move |_| {
            guard("pgq_cache_stats", || Ok((st0.stats_json(), JSON_SUBTYPE)))
        })?;
        let st1 = st.clone();
        conn.create_scalar_function("pgq_cache_clear", 0, direct, move |_| {
            guard("pgq_cache_clear", || {
                st1.clear();
                Ok(true)
            })
        })?;
    }

    // pgq_path(x, ...): concatenate integers and JSON arrays into one JSON array.
    conn.create_scalar_function("pgq_path", -1, det_json, |ctx| {
        guard("pgq_path", || {
            let mut out = Vec::new();
            for i in 0..ctx.len() {
                splice_json(ctx.get_raw(i), &mut out)?;
            }
            Ok((serde_json::Value::Array(out).to_string(), JSON_SUBTYPE))
        })
    })?;

    // pgq_path_tail(vp, k): drop the first element, decode node ids (id / k).
    conn.create_scalar_function("pgq_path_tail", 2, det_json, |ctx| {
        guard("pgq_path_tail", || {
            if matches!(ctx.get_raw(0), ValueRef::Null) {
                return Ok((None, None));
            }
            let arr = json_arr(ctx, 0)?;
            let k: i64 = ctx.get(1)?;
            let out: Vec<serde_json::Value> = arr
                .into_iter()
                .skip(1)
                .map(|v| match v.as_i64() {
                    Some(i) if k > 1 => i.div_euclid(k).into(),
                    _ => v,
                })
                .collect();
            Ok((Some(serde_json::Value::Array(out).to_string()), JSON_SUBTYPE))
        })
    })?;

    // pgq_check_cost(x): x if it is a finite number >= 0, else an error.
    conn.create_scalar_function(
        "pgq_check_cost",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            guard("pgq_check_cost", || {
                let v = match ctx.get_raw(0) {
                    ValueRef::Integer(i) => i as f64,
                    ValueRef::Real(f) => f,
                    ValueRef::Null => return Err(rusqlite::Error::UserFunctionError("pgq: edge cost is NULL".into())),
                    _ => return Err(rusqlite::Error::UserFunctionError("pgq: edge cost must be numeric".into())),
                };
                if !v.is_finite() || v < 0.0 {
                    return Err(rusqlite::Error::UserFunctionError(
                        format!("pgq: edge cost must be finite and >= 0 (got {v})").into(),
                    ));
                }
                Ok(v)
            })
        },
    )?;
    // pgq_ids_div(arr, k): decode every id (id / k).
    conn.create_scalar_function("pgq_ids_div", 2, det_json, |ctx| {
        guard("pgq_ids_div", || {
            if matches!(ctx.get_raw(0), ValueRef::Null) {
                return Ok((None, None));
            }
            let arr = json_arr(ctx, 0)?;
            let k: i64 = ctx.get(1)?;
            let out: Vec<serde_json::Value> = arr
                .into_iter()
                .map(|v| match v.as_i64() {
                    Some(i) if k > 1 => i.div_euclid(k).into(),
                    _ => v,
                })
                .collect();
            Ok((Some(serde_json::Value::Array(out).to_string()), JSON_SUBTYPE))
        })
    })?;

    // pgq_interleave(edges, vertices): [e1, v1, e2, v2, ...]
    conn.create_scalar_function("pgq_interleave", 2, det_json, |ctx| {
        guard("pgq_interleave", || {
            let e = json_arr(ctx, 0)?;
            let v = json_arr(ctx, 1)?;
            let mut out = Vec::with_capacity(e.len() + v.len());
            for i in 0..e.len().max(v.len()) {
                if let Some(x) = e.get(i) {
                    out.push(x.clone());
                }
                if let Some(x) = v.get(i) {
                    out.push(x.clone());
                }
            }
            Ok((serde_json::Value::Array(out).to_string(), JSON_SUBTYPE))
        })
    })?;

    Ok(())
}

//! Expression scope: rewriting property references, path functions and
//! `COLUMNS (...)` items into SQL over the bound aliases.

use crate::*;
use pgq_parser::{Tok, TokKind};
use std::collections::{BTreeSet, HashMap};

pub(crate) const PATH_FUNCS: &[&str] = &["path_length", "path_cost", "vertices", "edges", "element_id"];

/// Words never treated as unqualified property names.
pub(crate) const KEYWORDS: &[&str] = &[
    "and",
    "or",
    "not",
    "null",
    "true",
    "false",
    "is",
    "in",
    "like",
    "glob",
    "regexp",
    "match",
    "between",
    "case",
    "when",
    "then",
    "else",
    "end",
    "cast",
    "as",
    "integer",
    "int",
    "bigint",
    "real",
    "text",
    "blob",
    "numeric",
    "varchar",
    "double",
    "float",
    "boolean",
    "date",
    "timestamp",
    "collate",
    "nocase",
    "rtrim",
    "binary",
    "escape",
    "exists",
    "select",
    "from",
    "where",
    "distinct",
    "all",
    "current_date",
    "current_time",
    "current_timestamp",
    "asc",
    "desc",
    "isnull",
    "notnull",
    "over",
    "partition",
    "by",
    "order",
    "filter",
    "within",
    "group",
    "having",
    "limit",
    "offset",
    "union",
    "values",
    "with",
    "recursive",
];

pub(crate) fn is_keyword(s: &str) -> bool {
    KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(s))
}

pub(crate) fn tok_sql(t: &Tok) -> String {
    match t.kind {
        TokKind::QuotedIdent => qi(&t.text),
        _ => t.text.clone(),
    }
}

/// Split a token list on top-level `AND` (not the `AND` of `BETWEEN x AND y`).
pub(crate) fn split_conjuncts(toks: &[Tok]) -> Vec<Vec<Tok>> {
    let mut out = vec![Vec::new()];
    let mut depth = 0i32;
    let mut pending_between = 0;
    for t in toks {
        if t.kind == TokKind::Punct {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
        }
        if depth == 0 && t.is_kw("BETWEEN") {
            pending_between += 1;
        }
        if depth == 0 && t.is_kw("AND") {
            if pending_between > 0 {
                pending_between -= 1;
            } else {
                out.push(Vec::new());
                continue;
            }
        }
        if depth == 0 && (t.is_kw("OR")) {
            // a top-level OR makes the whole expression one conjunct
            return vec![toks.to_vec()];
        }
        out.last_mut().unwrap().push(t.clone());
    }
    out.retain(|c| !c.is_empty());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuantKind {
    Cte,
    Csr,
}

/// Per-combo rendering scope.
pub(crate) struct Scope<'a> {
    pub(crate) b: &'a Binder<'a>,
    pub(crate) combo: &'a Combo,
    /// Variables visible in this expression (`None` = all).
    pub(crate) only: Option<&'a str>,
    /// Allow path functions.
    pub(crate) paths: bool,
    /// Quantified-edge aliases by edge occurrence index.
    pub(crate) qalias: &'a HashMap<usize, String>,
    /// Key-space destinations: vertex variable -> SQL for its rowid key
    /// (`"_qN".d`); the vertex table is not joined for these.
    pub(crate) keyspace: &'a HashMap<String, String>,
}

/// Internal error text: a key-space destination was used through more than
/// its key; the combination is re-rendered with the vertex table joined.
pub(crate) const KEYSPACE_MISS: &str = "\u{0}pgq-keyspace-miss";

impl<'a> Scope<'a> {
    pub(crate) fn g(&self) -> &Graph {
        self.b.g
    }

    pub(crate) fn visible(&self, key: &str) -> bool {
        self.b.vars.contains_key(key) && self.only.is_none_or(|o| o == key)
    }

    /// Property names a variable may have across all of its candidate tables.
    pub(crate) fn all_prop_names(&self, key: &str) -> Vec<String> {
        all_prop_names(self.b, key)
    }

    /// `alias.rowid` of a variable, or its key-space expression.
    pub(crate) fn rowid(&self, key: &str) -> String {
        match self.keyspace.get(key) {
            Some(x) => x.clone(),
            None => format!("{}.rowid", self.b.vars[key].alias),
        }
    }

    pub(crate) fn prop(&self, key: &str, prop: &str) -> Result<String, PlanError> {
        let v = &self.b.vars[key];
        match v.kind {
            Kind::Vertex => {
                let t = &self.g().vertices[self.combo.vt[key].table];
                if let Some(x) = self.keyspace.get(key) {
                    match t.property(prop) {
                        Some(p) if t.refs_are_rowid(std::slice::from_ref(&p.column)) => return Ok(x.clone()),
                        Some(_) => return err(KEYSPACE_MISS),
                        None => {}
                    }
                }
                if let Some(p) = t.property(prop) {
                    return Ok(format!("{}.{}", v.alias, qi(&p.column)));
                }
                if self.all_prop_names(key).iter().any(|n| n.eq_ignore_ascii_case(prop)) {
                    return Ok("NULL".into());
                }
                err(format!(
                    "property {}.{} is never registered: element {} (label {}) exports properties {}",
                    v.name,
                    prop,
                    v.name,
                    t.label,
                    list_or_none(t.properties.iter().map(|p| p.name.to_string()))
                ))
            }
            Kind::Edge => {
                let ei = v.edge.unwrap();
                match &self.combo.edges[ei] {
                    EdgeChoice::Fixed { table, .. } => {
                        let t = &self.g().edges[*table];
                        if let Some(p) = t.property(prop) {
                            return Ok(format!("{}.{}", v.alias, qi(&p.column)));
                        }
                        if self.all_prop_names(key).iter().any(|n| n.eq_ignore_ascii_case(prop)) {
                            return Ok("NULL".into());
                        }
                        err(format!(
                            "property {}.{} is never registered: element {} (label {}) exports properties {}",
                            v.name,
                            prop,
                            v.name,
                            t.label,
                            list_or_none(t.properties.iter().map(|p| p.name.to_string()))
                        ))
                    }
                    EdgeChoice::Quant { tables } => {
                        if self.only == Some(key) {
                            // inside the quantified edge's own WHERE: one table per edge-list branch;
                            // the caller sets `only` and renders per table via `edge_table_override`.
                            let t = &self.g().edges[tables[0]];
                            if let Some(p) = t.property(prop) {
                                return Ok(format!("{}.{}", v.alias, qi(&p.column)));
                            }
                            return err(format!(
                                "property {}.{} is never registered: element {} (label {}) exports properties {}",
                                v.name,
                                prop,
                                v.name,
                                t.label,
                                list_or_none(t.properties.iter().map(|p| p.name.to_string()))
                            ));
                        }
                        err(format!("variable {} of a quantified edge can only be referenced in its own WHERE", v.name))
                    }
                }
            }
        }
    }

    pub(crate) fn whole(&self, key: &str) -> Result<String, PlanError> {
        if self.keyspace.contains_key(key) {
            return err(KEYSPACE_MISS);
        }
        let v = &self.b.vars[key];
        let props: Vec<Property> = match v.kind {
            Kind::Vertex => self.g().vertices[self.combo.vt[key].table].properties.clone(),
            Kind::Edge => match &self.combo.edges[v.edge.unwrap()] {
                EdgeChoice::Fixed { table, .. } => self.g().edges[*table].properties.clone(),
                EdgeChoice::Quant { .. } => {
                    return err(format!(
                        "variable {} of a quantified edge cannot be returned as a whole element",
                        v.name
                    ))
                }
            },
        };
        if props.is_empty() {
            return Ok("json_object()".into());
        }
        let parts: Vec<String> =
            props.iter().map(|p| format!("{}, {}.{}", qs(&p.name), v.alias, qi(&p.column))).collect();
        Ok(format!("json_object({})", parts.join(", ")))
    }

    pub(crate) fn element_id(&self, key: &str) -> Result<String, PlanError> {
        let v = &self.b.vars[key];
        let label = match v.kind {
            Kind::Vertex => self.g().vertices[self.combo.vt[key].table].label.clone(),
            Kind::Edge => match &self.combo.edges[v.edge.unwrap()] {
                EdgeChoice::Fixed { table, .. } => self.g().edges[*table].label.clone(),
                EdgeChoice::Quant { .. } => {
                    return err(format!("element_id is not available for the quantified edge {}", v.name))
                }
            },
        };
        Ok(format!("json_object('label', {}, 'rowid', {})", qs(&label), self.rowid(key)))
    }

    pub(crate) fn path_fn(&self, func: &str, pkey: &str) -> Result<String, PlanError> {
        let p = &self.b.paths[pkey];
        let vrow = |k: &str| self.rowid(k);
        match func {
            "path_length" => {
                let mut parts = Vec::new();
                for &ei in &p.edges {
                    match self.qalias.get(&ei) {
                        Some(a) => parts.push(format!("{a}.len")),
                        None => parts.push("1".into()),
                    }
                }
                if parts.is_empty() {
                    return Ok("0".into());
                }
                Ok(format!("({})", parts.join(" + ")))
            }
            "path_cost" => {
                let mut parts = Vec::new();
                for &ei in &p.edges {
                    match self.qalias.get(&ei) {
                        Some(a) => parts.push(format!("{a}.cost")),
                        None => match &self.combo.edges[ei] {
                            EdgeChoice::Fixed { table, .. } => {
                                let occ = &self.b.edges[ei];
                                let ea = self.b.vars[&occ.var].alias.clone();
                                parts.push(format!(
                                    "({})",
                                    edge_cost_expr(self.b, self.combo, ei, *table, &ea, self.qalias)?
                                ));
                            }
                            EdgeChoice::Quant { .. } => unreachable!(),
                        },
                    }
                }
                if parts.is_empty() {
                    return Ok("0".into());
                }
                Ok(format!("({})", parts.join(" + ")))
            }
            "vertices" | "edges" | "element_id" => {
                let mut args = Vec::new();
                if func != "edges" {
                    args.push(vrow(&p.nodes[0]));
                }
                for (i, &ei) in p.edges.iter().enumerate() {
                    let right = &p.nodes[i + 1];
                    match self.qalias.get(&ei) {
                        Some(a) => match func {
                            "vertices" => args.push(format!("{a}.vertices")),
                            "edges" => args.push(format!("{a}.edges")),
                            _ => args.push(format!("pgq_interleave({a}.edges, {a}.vertices)")),
                        },
                        None => {
                            let er = format!("{}.rowid", self.b.vars[&self.b.edges[ei].var].alias);
                            match func {
                                "vertices" => args.push(vrow(right)),
                                "edges" => args.push(er),
                                _ => {
                                    args.push(er);
                                    args.push(vrow(right));
                                }
                            }
                        }
                    }
                }
                Ok(format!("pgq_path({})", args.join(", ")))
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn render(&self, toks: &[Tok]) -> Result<String, PlanError> {
        let mut out = String::new();
        let mut i = 0;
        let mut prev_end: Option<usize> = None;
        while i < toks.len() {
            let t = &toks[i];
            if t.kind == TokKind::Param {
                return err(format!(
                    "bind parameter {} is not supported inside a graph query; use a literal, or filter the result outside",
                    t.text
                ));
            }
            let start = t.start;
            let prev_is_dot = i > 0 && toks[i - 1].is_punct(".");
            let next = toks.get(i + 1);
            let next_is_dot = next.is_some_and(|n| n.is_punct("."));
            let next_is_lparen = next.is_some_and(|n| n.is_punct("("));
            let key = lc(&t.text);
            let mut piece: Option<String> = None;
            let mut consumed = 1;
            if t.is_ident() && !prev_is_dot {
                if next_is_dot && self.visible(&key) {
                    match toks.get(i + 2) {
                        Some(p) if p.is_ident() => {
                            piece = Some(self.prop(&key, &p.text)?);
                            consumed = 3;
                        }
                        Some(p) if p.is_punct("*") => {
                            return err(format!("{}.* is only allowed as a COLUMNS item", t.text));
                        }
                        _ => {}
                    }
                } else if next_is_lparen
                    && t.kind == TokKind::Ident
                    && PATH_FUNCS.iter().any(|f| f.eq_ignore_ascii_case(&t.text))
                    && toks.get(i + 2).is_some_and(|a| a.is_ident())
                    && toks.get(i + 3).is_some_and(|c| c.is_punct(")"))
                {
                    let func = lc(&t.text);
                    let arg = lc(&toks[i + 2].text);
                    if self.b.paths.contains_key(&arg) {
                        if !self.paths {
                            return err(format!(
                                "{}({}) can only be used in the COLUMNS clause or the WHERE after the pattern",
                                func,
                                toks[i + 2].text
                            ));
                        }
                        piece = Some(self.path_fn(&func, &arg)?);
                        consumed = 4;
                    } else if func == "element_id" && self.visible(&arg) {
                        piece = Some(self.element_id(&arg)?);
                        consumed = 4;
                    } else if func != "element_id" && self.b.vars.contains_key(&arg) {
                        return err(format!(
                            "{}() expects a path variable, but {} is an element",
                            func,
                            toks[i + 2].text
                        ));
                    }
                } else if !next_is_dot && !next_is_lparen {
                    if self.visible(&key) && (t.kind == TokKind::QuotedIdent || !is_keyword(&t.text)) {
                        piece = Some(self.whole(&key)?);
                    } else if t.kind == TokKind::Ident && !is_keyword(&t.text) && !self.b.vars.contains_key(&key) {
                        // unqualified property: accept when exactly one visible element has it
                        let owners: Vec<&String> = self
                            .b
                            .order
                            .iter()
                            .filter(|k| self.visible(k))
                            .filter(|k| {
                                let v = &self.b.vars[*k];
                                !(v.kind == Kind::Edge
                                    && matches!(self.combo.edges[v.edge.unwrap()], EdgeChoice::Quant { .. })
                                    && self.only != Some(k.as_str()))
                            })
                            .filter(|k| self.all_prop_names(k).iter().any(|n| n.eq_ignore_ascii_case(&t.text)))
                            .collect();
                        if owners.len() == 1 {
                            piece = Some(self.prop(owners[0], &t.text)?);
                        }
                    }
                }
            }
            let piece = piece.unwrap_or_else(|| tok_sql(t));
            if let Some(pe) = prev_end {
                if pe < start {
                    out.push(' ');
                }
            }
            out.push_str(&piece);
            prev_end = Some(toks[i + consumed - 1].end);
            i += consumed;
        }
        Ok(out)
    }

    /// Variable keys referenced by a token list (outside of `x.` member positions).
    pub(crate) fn refs(&self, toks: &[Tok]) -> (BTreeSet<String>, bool) {
        refs(self.b, toks)
    }
}

pub(crate) fn refs(b: &Binder, toks: &[Tok]) -> (BTreeSet<String>, bool) {
    let mut set = BTreeSet::new();
    let mut has_path = false;
    for (i, t) in toks.iter().enumerate() {
        if !t.is_ident() || (i > 0 && toks[i - 1].is_punct(".")) {
            continue;
        }
        let k = lc(&t.text);
        if b.paths.contains_key(&k) {
            has_path = true;
        }
        if b.vars.contains_key(&k) {
            set.insert(k);
        } else if t.kind == TokKind::Ident
            && !is_keyword(&t.text)
            && !toks.get(i + 1).is_some_and(|n| n.is_punct("(") || n.is_punct("."))
        {
            // unqualified property: conservatively attribute to every owner
            for vk in b.vars.keys() {
                if all_prop_names(b, vk).iter().any(|n| n.eq_ignore_ascii_case(&t.text)) {
                    set.insert(vk.clone());
                }
            }
        }
    }
    (set, has_path)
}

pub(crate) fn all_prop_names(b: &Binder, key: &str) -> Vec<String> {
    let v = &b.vars[key];
    let mut names: Vec<String> = Vec::new();
    let mut push = |n: &str| {
        if !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
            names.push(n.to_string());
        }
    };
    match v.kind {
        Kind::Vertex => {
            for c in b.vcands.get(key).into_iter().flatten() {
                for p in &b.g.vertices[c.table].properties {
                    push(&p.name);
                }
            }
        }
        Kind::Edge => {
            for &e in &b.ecands[v.edge.unwrap()] {
                for p in &b.g.edges[e].properties {
                    push(&p.name);
                }
            }
        }
    }
    names
}

pub(crate) fn list_or_none(it: impl Iterator<Item = String>) -> String {
    let v: Vec<String> = it.collect();
    if v.is_empty() {
        "(none)".into()
    } else {
        v.join(", ")
    }
}

// ====================================================================== columns

#[derive(Clone, Debug)]
pub(crate) enum ColSpec {
    Expr(Vec<Tok>),
    Prop(String, String),
}

pub(crate) fn is_json_expr(toks: &[Tok], b: &Binder) -> bool {
    if toks.len() == 1 && toks[0].is_ident() && b.vars.contains_key(&lc(&toks[0].text)) {
        return true;
    }
    if toks.len() == 4
        && toks[0].kind == TokKind::Ident
        && ["vertices", "edges", "element_id"].iter().any(|f| toks[0].text.eq_ignore_ascii_case(f))
        && toks[1].is_punct("(")
        && toks[3].is_punct(")")
    {
        return true;
    }
    false
}

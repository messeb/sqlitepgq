//! Binding: variables, label resolution to vertex/edge tables, and the
//! enumeration of table combinations (one `UNION ALL` branch each).

use crate::*;
use pgq_parser::{Direction, PathMode, PathPrefix, Quantifier, Tok};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Vertex,
    Edge,
}

#[derive(Clone, Debug)]
pub(crate) struct Var {
    pub(crate) name: String,
    pub(crate) kind: Kind,
    pub(crate) labels: Option<Vec<String>>,
    pub(crate) filters: Vec<Vec<Tok>>,
    pub(crate) anonymous: bool,
    pub(crate) alias: String,
    /// Edge occurrence index for edges.
    pub(crate) edge: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct EdgeOcc {
    pub(crate) var: String,
    pub(crate) left: String,
    pub(crate) right: String,
    pub(crate) dir: Direction,
    pub(crate) quant: Option<Quantifier>,
    pub(crate) optional: bool,
    /// `COST expr` of the edge pattern.
    pub(crate) cost: Option<Vec<Tok>>,
    /// Path selector / mode of the pattern, applied to this (quantified) edge.
    pub(crate) sel: PathPrefix,
    pub(crate) mode: PathMode,
}

#[derive(Clone, Debug)]
pub(crate) struct PathVar {
    pub(crate) nodes: Vec<String>,
    pub(crate) edges: Vec<usize>,
}

/// Candidate table for a vertex variable: table index + optional sub-label bit mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VCand {
    pub(crate) table: VertexTableId,
    pub(crate) mask: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Orient {
    /// edge.src = left, edge.dst = right
    Fwd,
    /// edge.src = right, edge.dst = left
    Bwd,
    /// either of the above
    Either,
    /// Fwd and a reverse edge exists in the same table
    Both,
}

#[derive(Clone, Debug)]
pub(crate) enum EdgeChoice {
    Fixed { table: usize, orient: Orient },
    Quant { tables: Vec<usize> },
}

#[derive(Clone, Debug)]
pub(crate) struct Combo {
    pub(crate) vt: HashMap<String, VCand>,
    pub(crate) edges: Vec<EdgeChoice>,
}

pub(crate) struct Binder<'g> {
    pub(crate) g: &'g Graph,
    pub(crate) vars: HashMap<String, Var>,
    pub(crate) order: Vec<String>,
    pub(crate) edges: Vec<EdgeOcc>,
    pub(crate) paths: HashMap<String, PathVar>,
    /// Path variables whose element lists are needed (anything except `path_length(p)`).
    pub(crate) full_paths: HashSet<String>,
    /// Path variables whose `path_cost` is used.
    pub(crate) cost_paths: HashSet<String>,
    /// Pattern order: per pattern, node keys and edge occurrence indices.
    pub(crate) patterns: Vec<(Vec<String>, Vec<usize>)>,
    /// Per pattern: path mode (applied to its fixed elements).
    pub(crate) pmodes: Vec<PathMode>,
    pub(crate) vcands: HashMap<String, Vec<VCand>>,
    pub(crate) ecands: Vec<Vec<usize>>,
}

pub(crate) fn lc(s: &str) -> String {
    s.to_lowercase()
}

impl<'g> Binder<'g> {
    pub(crate) fn add_var(
        &mut self,
        var: &Option<String>,
        kind: Kind,
        labels: &Option<Vec<String>>,
        filter: Option<Vec<Tok>>,
        anon_counter: &mut usize,
    ) -> Result<String, PlanError> {
        let (key, name, anonymous) = match var {
            Some(v) => (lc(v), v.clone(), false),
            None => {
                *anon_counter += 1;
                let n = format!("_{}{}", if kind == Kind::Vertex { "v" } else { "e" }, anon_counter);
                (n.clone(), n, true)
            }
        };
        if let Some(existing) = self.vars.get_mut(&key) {
            if existing.kind != kind {
                return err(format!("variable {name} is used both as a vertex and as an edge"));
            }
            if kind == Kind::Edge {
                return err(format!("edge variable {name} occurs more than once in MATCH"));
            }
            if let Some(l) = labels {
                match &mut existing.labels {
                    None => existing.labels = Some(l.clone()),
                    Some(prev) => {
                        // same element: intersect label sets
                        let inter: Vec<String> =
                            prev.iter().filter(|p| l.iter().any(|x| x.eq_ignore_ascii_case(p))).cloned().collect();
                        if inter.is_empty() {
                            return err(format!("variable {name} is given incompatible labels"));
                        }
                        *prev = inter;
                    }
                }
            }
            if let Some(f) = filter {
                existing.filters.push(f);
            }
            return Ok(key);
        }
        let alias = qi(&name.to_lowercase());
        self.vars.insert(
            key.clone(),
            Var {
                name,
                kind,
                labels: labels.clone(),
                filters: filter.into_iter().collect(),
                anonymous,
                alias,
                edge: None,
            },
        );
        self.order.push(key.clone());
        Ok(key)
    }

    pub(crate) fn graph_label_list(&self) -> String {
        pgq_catalog::names::join(self.g.vertices.iter().map(|v| &v.label), ", ")
    }

    pub(crate) fn vertex_label_cands(&self, labels: &[String]) -> Result<Vec<VCand>, PlanError> {
        let mut out: Vec<VCand> = Vec::new();
        for l in labels {
            let mut found = false;
            for (i, v) in self.g.vertices.iter().enumerate() {
                if v.label.eq_ignore_ascii_case(l) {
                    found = true;
                    out.retain(|c| c.table != i);
                    out.push(VCand { table: VertexTableId(i), mask: None });
                } else if let Some(d) = &v.discriminator {
                    if let Some(bit) = d.sub_labels.iter().position(|s| s.eq_ignore_ascii_case(l)) {
                        found = true;
                        let m = 1u64 << bit;
                        match out.iter_mut().find(|c| c.table == i) {
                            Some(c) => {
                                if let Some(mm) = &mut c.mask {
                                    *mm |= m
                                }
                            }
                            None => out.push(VCand { table: VertexTableId(i), mask: Some(m) }),
                        }
                    }
                }
            }
            if !found {
                if self.g.edges.iter().any(|e| e.label.eq_ignore_ascii_case(l)) {
                    return err(format!("label {l} is an edge label, but is used on a vertex pattern"));
                }
                return err(format!(
                    "label {l} does not exist in property graph {} (vertex labels: {})",
                    self.g.name,
                    self.graph_label_list()
                ));
            }
        }
        Ok(out)
    }

    pub(crate) fn edge_label_cands(&self, labels: &Option<Vec<String>>) -> Result<Vec<usize>, PlanError> {
        match labels {
            None => Ok((0..self.g.edges.len()).collect()),
            Some(ls) => {
                let mut out = Vec::new();
                for l in ls {
                    let m: Vec<usize> = self
                        .g
                        .edges
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| e.label.eq_ignore_ascii_case(l))
                        .map(|(i, _)| i)
                        .collect();
                    if m.is_empty() {
                        if self.g.vertices.iter().any(|v| v.label.eq_ignore_ascii_case(l)) {
                            return err(format!("label {l} is a vertex label, but is used on an edge pattern"));
                        }
                        return err(format!(
                            "edge label {l} does not exist in property graph {} (edge labels: {})",
                            self.g.name,
                            pgq_catalog::names::join(self.g.edges.iter().map(|e| &e.label), ", ")
                        ));
                    }
                    for i in m {
                        if !out.contains(&i) {
                            out.push(i);
                        }
                    }
                }
                Ok(out)
            }
        }
    }

    /// Vertex tables an edge occurrence allows at the side of `v`.
    pub(crate) fn edge_side_tables(
        &self,
        occ: &EdgeOcc,
        v: &str,
        labelled_only: bool,
    ) -> Option<BTreeSet<VertexTableId>> {
        let ev = &self.vars[&occ.var];
        if labelled_only && ev.labels.is_none() {
            return None;
        }
        let cands = self.edge_label_cands(&ev.labels).ok()?;
        let is_left = occ.left == v;
        let is_right = occ.right == v;
        let mut set = BTreeSet::new();
        // other end's label constraint, if explicitly labelled
        let other = if is_left { &occ.right } else { &occ.left };
        let other_tables: Option<Vec<VertexTableId>> = self.vars[other]
            .labels
            .as_ref()
            .and_then(|l| self.vertex_label_cands(l).ok())
            .map(|c| c.into_iter().map(|c| c.table).collect());
        let fits = |t: VertexTableId| other_tables.as_ref().is_none_or(|o| o.contains(&t));
        for ei in cands {
            let e = &self.g.edges[ei];
            let quant = occ.quant.is_some();
            let (fwd, bwd) = match occ.dir {
                Direction::Right => (true, false),
                Direction::Left => (false, true),
                Direction::Any | Direction::Both => (true, true),
            };
            if quant {
                // a quantified edge can pass through either endpoint table
                set.insert(e.src);
                set.insert(e.dst);
                continue;
            }
            // fwd: edge.src at left, edge.dst at right
            if is_left {
                if fwd && fits(e.dst) {
                    set.insert(e.src);
                }
                if bwd && fits(e.src) {
                    set.insert(e.dst);
                }
            }
            if is_right {
                if fwd && fits(e.src) {
                    set.insert(e.dst);
                }
                if bwd && fits(e.dst) {
                    set.insert(e.src);
                }
            }
        }
        Some(set)
    }

    pub(crate) fn resolve_vertices(&mut self) -> Result<(), PlanError> {
        for key in self.order.clone() {
            let v = self.vars[&key].clone();
            if v.kind != Kind::Vertex {
                continue;
            }
            let cands = if let Some(l) = &v.labels {
                self.vertex_label_cands(l)?
            } else if let Some(i) = self.g.vertices.iter().position(|t| t.label.eq_ignore_ascii_case(&v.name)) {
                vec![VCand { table: VertexTableId(i), mask: None }]
            } else {
                // infer from adjacent labelled edges
                let mut acc: Option<BTreeSet<VertexTableId>> = None;
                for occ in &self.edges {
                    if occ.left != key && occ.right != key {
                        continue;
                    }
                    if let Some(s) = self.edge_side_tables(occ, &key, true) {
                        acc = Some(match acc {
                            None => s,
                            Some(a) => a.intersection(&s).cloned().collect(),
                        });
                    }
                }
                match acc {
                    Some(s) if s.len() == 1 => vec![VCand { table: *s.iter().next().unwrap(), mask: None }],
                    Some(s) if s.is_empty() => {
                        return err(format!(
                            "vertex pattern ({}) has no label and no vertex table fits its edges",
                            v.name
                        ))
                    }
                    Some(s) => {
                        // ambiguous: allow every fitting table (a UNION ALL branch each)
                        s.into_iter().map(|t| VCand { table: t, mask: None }).collect()
                    }
                    None => {
                        if self.g.vertices.len() == 1 {
                            vec![VCand { table: VertexTableId(0), mask: None }]
                        } else {
                            // every vertex table; combinations without a fitting edge are pruned
                            self.g.vertex_ids().map(|t| VCand { table: t, mask: None }).collect()
                        }
                    }
                }
            };
            self.vcands.insert(key, cands);
        }
        Ok(())
    }

    pub(crate) fn enumerate(&self, max: usize) -> Result<Vec<Combo>, PlanError> {
        let vkeys: Vec<&String> = self.order.iter().filter(|k| self.vars[*k].kind == Kind::Vertex).collect();
        let mut combos = Vec::new();
        let mut assign: HashMap<String, VCand> = HashMap::new();
        self.enum_vertices(&vkeys, 0, &mut assign, &mut combos, max)?;
        Ok(combos)
    }

    pub(crate) fn enum_vertices(
        &self,
        vkeys: &[&String],
        i: usize,
        assign: &mut HashMap<String, VCand>,
        out: &mut Vec<Combo>,
        max: usize,
    ) -> Result<(), PlanError> {
        if i == vkeys.len() {
            let mut choices: Vec<EdgeChoice> = Vec::new();
            return self.enum_edges(0, assign, &mut choices, out, max);
        }
        for c in &self.vcands[vkeys[i]] {
            assign.insert(vkeys[i].clone(), *c);
            self.enum_vertices(vkeys, i + 1, assign, out, max)?;
        }
        assign.remove(vkeys[i]);
        Ok(())
    }

    pub(crate) fn enum_edges(
        &self,
        i: usize,
        assign: &HashMap<String, VCand>,
        choices: &mut Vec<EdgeChoice>,
        out: &mut Vec<Combo>,
        max: usize,
    ) -> Result<(), PlanError> {
        if i == self.edges.len() {
            if out.len() >= max {
                return err(format!(
                    "pattern expands to more than {max} table combinations; add labels to narrow it down"
                ));
            }
            out.push(Combo { vt: assign.clone(), edges: choices.clone() });
            return Ok(());
        }
        let occ = &self.edges[i];
        let lt = assign[&occ.left].table;
        let rt = assign[&occ.right].table;
        if let Some(q) = occ.quant {
            // tables usable for traversal
            let tables: Vec<usize> = self.ecands[i].clone();
            let mut touch = BTreeSet::new();
            for &e in &tables {
                touch.insert(self.g.edges[e].src);
                touch.insert(self.g.edges[e].dst);
            }
            let zero_ok = q.min == 0 && lt == rt;
            let reach_ok = touch.contains(&lt) && touch.contains(&rt) && q.max != Some(0);
            if !(zero_ok || reach_ok) {
                return Ok(());
            }
            choices.push(EdgeChoice::Quant { tables });
            self.enum_edges(i + 1, assign, choices, out, max)?;
            choices.pop();
            return Ok(());
        }
        for &e in &self.ecands[i] {
            let et = &self.g.edges[e];
            let fwd = et.src == lt && et.dst == rt;
            let bwd = et.src == rt && et.dst == lt;
            let orient = match occ.dir {
                Direction::Right if fwd => Some(Orient::Fwd),
                Direction::Left if bwd => Some(Orient::Bwd),
                Direction::Any if fwd && bwd => Some(Orient::Either),
                Direction::Any if fwd => Some(Orient::Fwd),
                Direction::Any if bwd => Some(Orient::Bwd),
                Direction::Both if fwd && bwd => Some(Orient::Both),
                _ => None,
            };
            if let Some(orient) = orient {
                choices.push(EdgeChoice::Fixed { table: e, orient });
                self.enum_edges(i + 1, assign, choices, out, max)?;
                choices.pop();
            }
        }
        Ok(())
    }
}

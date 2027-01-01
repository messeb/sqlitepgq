//! Domain service: resolve a graph definition (DDL AST) against the database
//! schema into a valid [`PropertyGraph`].

use crate::error::{CatalogError, ElementKind};
use crate::model::{Discriminator, EdgeTable, Property, PropertyGraph, VertexTable, VertexTableId};
use crate::names::{join, ColumnName, ElementName, GraphName, Label, SchemaName};
use crate::schema::{SchemaIntrospector, TableSchema};
use pgq_parser::{CreateGraph, EdgeTableDef, EndpointDef, PropertiesDef, VertexTableDef};

type R<T> = Result<T, CatalogError>;

/// Stateless; all schema access goes through the [`SchemaIntrospector`] port.
pub struct GraphDefinitionService<'s> {
    schema: &'s dyn SchemaIntrospector,
}

fn find_col(t: &TableSchema, name: &str) -> R<ColumnName> {
    t.columns.iter().find(|c| c.name == name).map(|c| c.name.clone()).ok_or_else(|| CatalogError::ColumnNotFound {
        column: name.to_string(),
        table: t.name.to_string(),
        available: t.column_names(),
    })
}

fn resolve_properties(def: &PropertiesDef, t: &TableSchema) -> R<Vec<Property>> {
    Ok(match def {
        PropertiesDef::All => t.columns.iter().map(|c| Property::column(c.name.clone())).collect(),
        PropertiesDef::AllExcept(ex) => {
            for e in ex {
                find_col(t, e)?;
            }
            t.columns
                .iter()
                .filter(|c| !ex.iter().any(|e| c.name == *e))
                .map(|c| Property::column(c.name.clone()))
                .collect()
        }
        PropertiesDef::List(l) => {
            let mut v: Vec<Property> = Vec::new();
            for (col, name) in l {
                let c = find_col(t, col)?;
                if v.iter().any(|p| p.name == *name) {
                    return Err(CatalogError::DuplicateProperty { property: name.clone(), table: t.name.to_string() });
                }
                v.push(Property::new(name.as_str(), c));
            }
            v
        }
        PropertiesDef::None => Vec::new(),
    })
}

fn find_vertex(vs: &[VertexTable], name: &str) -> R<VertexTableId> {
    vs.iter()
        .position(|v| v.name == name)
        .or_else(|| vs.iter().position(|v| v.table == name))
        .or_else(|| vs.iter().position(|v| v.label == name))
        .map(VertexTableId)
        .ok_or_else(|| CatalogError::VertexTableNotInGraph { name: name.to_string() })
}

impl<'s> GraphDefinitionService<'s> {
    pub fn new(schema: &'s dyn SchemaIntrospector) -> Self {
        GraphDefinitionService { schema }
    }

    /// Validate a `CREATE PROPERTY GRAPH` and resolve it into a [`PropertyGraph`].
    pub fn define(&self, c: &CreateGraph) -> R<PropertyGraph> {
        let mut vertices: Vec<VertexTable> = Vec::new();
        for d in &c.vertex_tables {
            let v = self.vertex(d)?;
            if vertices.iter().any(|x| x.name == v.name) {
                return Err(CatalogError::DuplicateElementTable {
                    kind: ElementKind::Vertex,
                    name: v.name.to_string(),
                });
            }
            vertices.push(v);
        }
        let mut edges: Vec<EdgeTable> = Vec::new();
        for d in &c.edge_tables {
            let e = self.edge(d, &vertices)?;
            if edges.iter().any(|x| x.name == e.name) {
                return Err(CatalogError::DuplicateElementTable { kind: ElementKind::Edge, name: e.name.to_string() });
            }
            edges.push(e);
        }
        let g = PropertyGraph { name: GraphName::new(c.name.as_str()), vertices, edges };
        let mut seen: Vec<&Label> = Vec::new();
        for l in g.labels() {
            if seen.contains(&l) {
                return Err(CatalogError::DuplicateLabel { label: l.to_string() });
            }
            seen.push(l);
        }
        self.check_edges_complete(&g)?;
        Ok(g)
    }

    fn vertex(&self, d: &VertexTableDef) -> R<VertexTable> {
        let schema = d.schema.as_deref().map(SchemaName::from);
        let t = self.schema.table(schema.as_ref(), &d.table)?;
        let pks = t.primary_key();
        let key: Vec<ColumnName> = match &d.key {
            Some(k) => k.iter().map(|c| find_col(&t, c)).collect::<R<_>>()?,
            None => pks.iter().map(|c| c.name.clone()).collect(),
        };
        if t.without_rowid {
            return Err(CatalogError::WithoutRowid { table: t.name.to_string() });
        }
        let key_is_rowid = pks.len() == 1
            && key.len() == 1
            && pks[0].name == key[0]
            && pks[0].decl_type.eq_ignore_ascii_case("INTEGER");
        let properties = resolve_properties(&d.properties, &t)?;
        let name = ElementName::new(d.alias.clone().unwrap_or_else(|| d.table.clone()));
        let label = Label::new(d.label.clone().unwrap_or_else(|| name.to_string()));
        let discriminator = match &d.discriminator {
            Some((col, subs)) => {
                let c = find_col(&t, col)?;
                if subs.len() > 63 {
                    return Err(CatalogError::TooManySubLabels);
                }
                Some(Discriminator { column: c, sub_labels: subs.iter().map(Label::from).collect() })
            }
            None => None,
        };
        Ok(VertexTable { name, table: t.name, schema, label, key, key_is_rowid, properties, discriminator })
    }

    fn edge(&self, d: &EdgeTableDef, vs: &[VertexTable]) -> R<EdgeTable> {
        let schema = d.schema.as_deref().map(SchemaName::from);
        let t = self.schema.table(schema.as_ref(), &d.table)?;
        let mut used = Vec::new();
        let (src, src_key, src_ref) = self.endpoint(schema.as_ref(), &t, &d.source, "SOURCE", vs, &mut used)?;
        let (dst, dst_key, dst_ref) =
            self.endpoint(schema.as_ref(), &t, &d.destination, "DESTINATION", vs, &mut used)?;
        let properties = resolve_properties(&d.properties, &t)?;
        let name = ElementName::new(d.alias.clone().unwrap_or_else(|| d.table.clone()));
        let label = Label::new(d.label.clone().unwrap_or_else(|| name.to_string()));
        let cost = match &d.cost {
            Some(c) => Some(find_col(&t, c)?),
            None => None,
        };
        Ok(EdgeTable {
            name,
            table: t.name,
            schema,
            label,
            src,
            src_key,
            src_ref,
            dst,
            dst_key,
            dst_ref,
            properties,
            cost,
        })
    }

    #[allow(clippy::type_complexity)]
    fn endpoint(
        &self,
        eschema: Option<&SchemaName>,
        et: &TableSchema,
        ep: &EndpointDef,
        which: &str,
        vs: &[VertexTable],
        used_fk: &mut Vec<i64>,
    ) -> R<(VertexTableId, Vec<ColumnName>, Vec<ColumnName>)> {
        let etable = et.name.as_str();
        let vi = find_vertex(vs, &ep.table)?;
        let v = &vs[vi];
        let vt = self.schema.table(v.schema.as_ref(), &v.table)?;
        match &ep.key {
            Some(k) => {
                let key: Vec<ColumnName> = k.iter().map(|c| find_col(et, c)).collect::<R<_>>()?;
                let refs: Vec<ColumnName> = match &ep.ref_cols {
                    Some(r) => r.iter().map(|c| find_col(&vt, c)).collect::<R<_>>()?,
                    None => {
                        if v.key.is_empty() {
                            return Err(CatalogError::Invalid(format!(
                                "vertex table {} has no primary key; list the referenced columns in {which} KEY ... REFERENCES {} (...)",
                                v.name, v.name
                            )));
                        }
                        v.key.clone()
                    }
                };
                if refs.len() != key.len() {
                    return Err(CatalogError::Invalid(format!(
                        "the {which} KEY of edge table {} has {} column(s) ({}), but REFERENCES {} lists {} column(s) ({})",
                        etable,
                        key.len(),
                        join(&key, ", "),
                        v.name,
                        refs.len(),
                        join(&refs, ", ")
                    )));
                }
                Ok((vi, key, refs))
            }
            None => {
                // infer from declared foreign keys
                let fks = self.schema.foreign_keys(eschema, &et.name)?;
                let mut ids: Vec<i64> = fks.iter().filter(|f| f.table == v.table.as_str()).map(|f| f.id).collect();
                ids.dedup();
                if ids.is_empty() {
                    return Err(CatalogError::Invalid(format!(
                        "no foreign key from {etable} to {} found; use {which} KEY (...) REFERENCES {} (...)",
                        v.table, v.name
                    )));
                }
                let avail: Vec<i64> = ids.iter().filter(|i| !used_fk.contains(i)).cloned().collect();
                if ids.len() > 1 {
                    return Err(CatalogError::Invalid(format!(
                        "multiple primary key - foreign key relationships detected between {etable} and {}; please explicitly define the {which} KEY (...) REFERENCES {} (...)",
                        v.table, v.name
                    )));
                }
                let id = *avail.first().unwrap_or(&ids[0]);
                used_fk.push(id);
                let parts: Vec<_> = fks.iter().filter(|f| f.id == id).collect();
                let key: Vec<ColumnName> = parts.iter().map(|f| f.from.clone()).collect();
                let refs: Vec<ColumnName> = if parts.iter().all(|f| f.to.is_some()) {
                    parts.iter().map(|f| f.to.clone().unwrap()).collect()
                } else {
                    v.key.clone()
                };
                if refs.len() != key.len() {
                    return Err(CatalogError::Invalid(format!(
                        "could not resolve the referenced key of {etable} -> {}",
                        v.table
                    )));
                }
                Ok((vi, key, refs))
            }
        }
    }

    /// Every edge key must reference an existing vertex row.
    fn check_edges_complete(&self, g: &PropertyGraph) -> R<()> {
        for (i, e) in g.edges.iter().enumerate() {
            for ep in [e.source(), e.destination()] {
                if let Some(b) = self.schema.first_dangling_key(g, i, ep)? {
                    let v = g.vertex(ep.vertex);
                    return Err(CatalogError::Invalid(format!(
                        "incomplete edge: a row of edge table {} has {} key ({}) = {b}, which references no row in vertex table {} ({}); every edge key must reference an existing vertex",
                        e.name,
                        ep.role,
                        join(ep.key, ", "),
                        v.name,
                        join(ep.refs, ", ")
                    )));
                }
            }
        }
        Ok(())
    }
}

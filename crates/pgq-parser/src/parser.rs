//! Recursive-descent parser for SQL/PGQ DDL and GRAPH_TABLE queries.

use crate::ast::*;
use crate::lexer::{tokenize, Tok, TokKind};
use crate::ParseError;

pub struct Parser<'a> {
    src: &'a str,
    toks: Vec<Tok>,
    pos: usize,
}

type PResult<T> = Result<T, ParseError>;

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> PResult<Self> {
        Ok(Parser { src, toks: tokenize(src)?, pos: 0 })
    }

    // ------------------------------------------------------------ helpers

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.toks.get(self.pos + n)
    }
    fn offset(&self) -> usize {
        self.peek().map(|t| t.start).unwrap_or(self.src.len())
    }
    fn err<T>(&self, msg: impl Into<String>) -> PResult<T> {
        Err(ParseError::new(self.src, self.offset(), msg))
    }
    fn describe_current(&self) -> String {
        match self.peek() {
            None => "end of input".into(),
            Some(t) => match t.kind {
                TokKind::QuotedIdent => format!("\"{}\"", t.text),
                _ => format!("'{}'", t.text),
            },
        }
    }
    fn expected<T>(&self, what: &str) -> PResult<T> {
        self.err(format!("expected {what}, found {}", self.describe_current()))
    }
    fn at_kw(&self, kw: &str) -> bool {
        self.peek().is_some_and(|t| t.is_kw(kw))
    }
    fn at_kw_n(&self, n: usize, kw: &str) -> bool {
        self.peek_at(n).is_some_and(|t| t.is_kw(kw))
    }
    fn at_punct(&self, p: &str) -> bool {
        self.peek().is_some_and(|t| t.is_punct(p))
    }
    fn at_punct_n(&self, n: usize, p: &str) -> bool {
        self.peek_at(n).is_some_and(|t| t.is_punct(p))
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.at_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn eat_punct(&mut self, p: &str) -> bool {
        if self.at_punct(p) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_kw(&mut self, kw: &str) -> PResult<()> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            self.expected(&kw.to_uppercase())
        }
    }
    fn expect_punct(&mut self, p: &str) -> PResult<()> {
        if self.eat_punct(p) {
            Ok(())
        } else {
            self.expected(&format!("'{p}'"))
        }
    }
    fn ident(&mut self, what: &str) -> PResult<String> {
        match self.peek() {
            Some(t) if t.is_ident() => {
                let s = t.text.clone();
                self.pos += 1;
                Ok(s)
            }
            _ => self.expected(what),
        }
    }
    fn at_end(&self) -> bool {
        self.pos >= self.toks.len() || (self.at_punct(";") && self.pos + 1 == self.toks.len())
    }
    fn expect_end(&mut self) -> PResult<()> {
        self.eat_punct(";");
        if self.pos < self.toks.len() {
            return self.err(format!("unexpected {} after end of statement", self.describe_current()));
        }
        Ok(())
    }
    fn uint(&mut self, what: &str) -> PResult<u32> {
        match self.peek() {
            Some(t) if t.kind == TokKind::Num => {
                let v = t.text.parse::<u32>().map_err(|_| {
                    ParseError::new(self.src, t.start, format!("{what} must be an unsigned integer, got {}", t.text))
                })?;
                self.pos += 1;
                Ok(v)
            }
            _ => self.expected(what),
        }
    }

    /// `name` or `schema.name`; returns (schema, name).
    fn qualified_name(&mut self, what: &str) -> PResult<(Option<String>, String)> {
        let first = self.ident(what)?;
        if self.at_punct(".") && self.peek_at(1).is_some_and(|t| t.is_ident()) {
            self.pos += 1;
            let second = self.ident(what)?;
            return Ok((Some(first), second));
        }
        Ok((None, first))
    }

    fn ident_list(&mut self, what: &str) -> PResult<Vec<String>> {
        self.expect_punct("(")?;
        let mut v = vec![self.ident(what)?];
        while self.eat_punct(",") {
            v.push(self.ident(what)?);
        }
        self.expect_punct(")")?;
        Ok(v)
    }

    // ------------------------------------------------------------ DDL

    pub fn statement(&mut self) -> PResult<Statement> {
        if self.eat_kw("CREATE") {
            let or_replace = if self.eat_kw("OR") {
                self.expect_kw("REPLACE")?;
                true
            } else {
                false
            };
            if self.at_kw("TEMP") || self.at_kw("TEMPORARY") {
                return self.err("temporary property graphs are not supported");
            }
            self.expect_kw("PROPERTY")?;
            self.expect_kw("GRAPH")?;
            let mut if_not_exists = false;
            if self.at_kw("IF") {
                self.pos += 1;
                self.expect_kw("NOT")?;
                self.expect_kw("EXISTS")?;
                if_not_exists = true;
            }
            if or_replace && if_not_exists {
                return self.err("OR REPLACE and IF NOT EXISTS cannot be combined");
            }
            let (_, name) = self.qualified_name("property graph name")?;
            self.expect_kw("VERTEX")?;
            self.expect_kw("TABLES")?;
            self.expect_punct("(")?;
            let mut vertex_tables = vec![self.vertex_table()?];
            while self.eat_punct(",") {
                vertex_tables.push(self.vertex_table()?);
            }
            self.expect_punct(")")?;
            let mut edge_tables = Vec::new();
            if self.eat_kw("EDGE") {
                self.expect_kw("TABLES")?;
                self.expect_punct("(")?;
                edge_tables.push(self.edge_table()?);
                while self.eat_punct(",") {
                    edge_tables.push(self.edge_table()?);
                }
                self.expect_punct(")")?;
            }
            self.expect_end()?;
            Ok(Statement::CreateGraph(CreateGraph { name, or_replace, if_not_exists, vertex_tables, edge_tables }))
        } else if self.eat_kw("DROP") {
            self.expect_kw("PROPERTY")?;
            self.expect_kw("GRAPH")?;
            let mut if_exists = false;
            if self.eat_kw("IF") {
                self.expect_kw("EXISTS")?;
                if_exists = true;
            }
            let (_, name) = self.qualified_name("property graph name")?;
            self.expect_end()?;
            Ok(Statement::DropGraph { name, if_exists })
        } else {
            self.expected("CREATE PROPERTY GRAPH or DROP PROPERTY GRAPH")
        }
    }

    fn opt_alias(&mut self) -> PResult<Option<String>> {
        if self.eat_kw("AS") {
            Ok(Some(self.ident("table alias")?))
        } else {
            Ok(None)
        }
    }

    fn properties(&mut self) -> PResult<Option<PropertiesDef>> {
        if self.at_kw("NO") && self.at_kw_n(1, "PROPERTIES") {
            self.pos += 2;
            return Ok(Some(PropertiesDef::None));
        }
        if self.at_kw("ALL") && self.at_kw_n(1, "PROPERTIES") {
            self.pos += 2;
            return Ok(Some(PropertiesDef::All));
        }
        if !self.eat_kw("PROPERTIES") {
            return Ok(None);
        }
        self.eat_kw("ARE");
        if self.eat_kw("ALL") {
            self.expect_kw("COLUMNS")?;
            if self.eat_kw("EXCEPT") {
                let cols = self.ident_list("column name")?;
                return Ok(Some(PropertiesDef::AllExcept(cols)));
            }
            return Ok(Some(PropertiesDef::All));
        }
        self.expect_punct("(")?;
        let mut v = Vec::new();
        loop {
            let col = self.ident("column name")?;
            let name = if self.eat_kw("AS") { self.ident("property name")? } else { col.clone() };
            v.push((col, name));
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect_punct(")")?;
        Ok(Some(PropertiesDef::List(v)))
    }

    /// Parses `[PROPERTIES ...] [LABEL l [IN col (a, b)]] [DEFAULT LABEL]` in any order.
    #[allow(clippy::type_complexity)]
    fn props_and_label(
        &mut self,
        allow_discriminator: bool,
    ) -> PResult<(PropertiesDef, Option<String>, Option<(String, Vec<String>)>)> {
        let mut props = None;
        let mut label = None;
        let mut disc = None;
        loop {
            if let Some(p) = self.properties()? {
                if props.is_some() {
                    return self.err("PROPERTIES specified more than once");
                }
                props = Some(p);
                continue;
            }
            if self.at_kw("DEFAULT") && self.at_kw_n(1, "LABEL") {
                self.pos += 2;
                continue;
            }
            if self.eat_kw("LABEL") {
                if label.is_some() {
                    return self.err("only one LABEL per element table is supported");
                }
                label = Some(self.ident("label name")?);
                if self.at_kw("IN") {
                    if !allow_discriminator {
                        return self.err("label inheritance (IN) is only supported for vertex tables");
                    }
                    self.pos += 1;
                    let col = self.ident("discriminator column")?;
                    let subs = self.ident_list("sub-label")?;
                    disc = Some((col, subs));
                }
                continue;
            }
            break;
        }
        Ok((props.unwrap_or(PropertiesDef::All), label, disc))
    }

    fn vertex_table(&mut self) -> PResult<VertexTableDef> {
        let (schema, table) = self.qualified_name("vertex table name")?;
        let alias = self.opt_alias()?;
        let key = if self.eat_kw("KEY") { Some(self.ident_list("key column")?) } else { None };
        let (properties, label, discriminator) = self.props_and_label(true)?;
        Ok(VertexTableDef { table, schema, alias, key, properties, label, discriminator })
    }

    fn endpoint(&mut self, kw: &str) -> PResult<EndpointDef> {
        self.expect_kw(kw)?;
        if self.eat_kw("KEY") {
            let key = self.ident_list("key column")?;
            self.expect_kw("REFERENCES")?;
            let table = self.ident("vertex table name")?;
            let ref_cols = if self.at_punct("(") { Some(self.ident_list("referenced column")?) } else { None };
            if let Some(r) = &ref_cols {
                if r.len() != key.len() {
                    return self.err(format!(
                        "the {kw} KEY has {} column(s) ({}), but REFERENCES {table} lists {} column(s) ({})",
                        key.len(),
                        key.join(", "),
                        r.len(),
                        r.join(", ")
                    ));
                }
            }
            Ok(EndpointDef { key: Some(key), table, ref_cols })
        } else {
            let table = self.ident("vertex table name")?;
            Ok(EndpointDef { key: None, table, ref_cols: None })
        }
    }

    fn edge_table(&mut self) -> PResult<EdgeTableDef> {
        let (schema, table) = self.qualified_name("edge table name")?;
        let alias = self.opt_alias()?;
        let key = if self.eat_kw("KEY") { Some(self.ident_list("key column")?) } else { None };
        let source = self.endpoint("SOURCE")?;
        let destination = self.endpoint("DESTINATION")?;
        let mut cost = if self.eat_kw("COST") { Some(self.ident("cost column")?) } else { None };
        let (properties, label, _) = self.props_and_label(false)?;
        if self.eat_kw("COST") {
            if cost.is_some() {
                return self.err("COST specified more than once");
            }
            cost = Some(self.ident("cost column")?);
        }
        Ok(EdgeTableDef { table, schema, alias, key, source, destination, properties, label, cost })
    }

    // ------------------------------------------------------------ queries

    /// Accepts `MATCH ... [WHERE ...] [COLUMNS (...)]`, optionally wrapped in
    /// `[SELECT * ] [FROM] GRAPH_TABLE ( graph MATCH ... )`.
    pub fn query(&mut self) -> PResult<GraphTableQuery> {
        if self.at_kw("SELECT") && self.at_punct_n(1, "*") && self.at_kw_n(2, "FROM") {
            self.pos += 3;
        }
        self.eat_kw("FROM");
        let wrapped = if self.at_kw("GRAPH_TABLE") {
            self.pos += 1;
            true
        } else if self.at_kw("GRAPH") && self.at_kw_n(1, "TABLE") {
            self.pos += 2;
            true
        } else {
            false
        };
        let mut graph = None;
        if wrapped {
            self.expect_punct("(")?;
            graph = Some(self.qualified_name("property graph name")?.1);
        }
        let mut q = self.match_body(wrapped)?;
        q.graph = graph;
        if wrapped {
            self.expect_punct(")")?;
        }
        self.expect_end()?;
        Ok(q)
    }

    fn match_body(&mut self, wrapped: bool) -> PResult<GraphTableQuery> {
        if self.at_kw("OPTIONAL") {
            return self.err("OPTIONAL MATCH is not supported; use an optional edge (->?)");
        }
        self.expect_kw("MATCH")?;
        let mut patterns = vec![self.path_pattern()?];
        while self.eat_punct(",") {
            patterns.push(self.path_pattern()?);
        }
        let where_ = if self.eat_kw("WHERE") {
            Some(self.expr(&|p: &Parser, depth| {
                depth == 0 && (p.at_kw("COLUMNS") || (wrapped && p.at_punct(")")) || p.at_punct(";"))
            })?)
        } else {
            None
        };
        let columns = if self.eat_kw("COLUMNS") {
            self.expect_punct("(")?;
            let mut cols = Vec::new();
            loop {
                cols.push(self.column_item()?);
                if !self.eat_punct(",") {
                    break;
                }
            }
            self.expect_punct(")")?;
            Some(cols)
        } else {
            None
        };
        if !wrapped && !self.at_end() {
            return self.err(format!("expected WHERE, COLUMNS or end of query, found {}", self.describe_current()));
        }
        Ok(GraphTableQuery { graph: None, patterns, where_, columns })
    }

    fn column_item(&mut self) -> PResult<ColumnItem> {
        if self.at_punct("*") && (self.at_punct_n(1, ",") || self.at_punct_n(1, ")")) {
            self.pos += 1;
            return Ok(ColumnItem::Star);
        }
        let mut expr = self.expr(&|p: &Parser, depth| depth == 0 && (p.at_punct(",") || p.at_punct(")")))?;
        let mut alias = None;
        let n = expr.toks.len();
        if n >= 3 && expr.toks[n - 2].is_kw("AS") && expr.toks[n - 1].is_ident() {
            alias = Some(expr.toks[n - 1].text.clone());
            expr.toks.truncate(n - 2);
            let end = expr.toks.last().unwrap().end;
            expr.end = end;
            expr.text = self.src[expr.start..end].to_string();
        }
        Ok(ColumnItem::Expr { expr, alias })
    }

    /// Collects a balanced token sequence until `stop(parser, depth)` is true.
    fn expr(&mut self, stop: &dyn Fn(&Parser, usize) -> bool) -> PResult<Expr> {
        let start_pos = self.pos;
        let mut depth = 0usize;
        loop {
            let Some(t) = self.peek() else {
                if depth > 0 {
                    return self.err("unbalanced parentheses in expression");
                }
                break;
            };
            if stop(self, depth) {
                break;
            }
            if t.kind == TokKind::Punct {
                match t.text.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => {
                        if depth == 0 {
                            return self.err(format!("unexpected '{}' in expression", t.text));
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
            }
            self.pos += 1;
        }
        if self.pos == start_pos {
            return self.expected("expression");
        }
        let toks = self.toks[start_pos..self.pos].to_vec();
        let start = toks[0].start;
        let end = toks.last().unwrap().end;
        Ok(Expr { text: self.src[start..end].to_string(), toks, start, end })
    }

    fn path_pattern(&mut self) -> PResult<PathPattern> {
        let start = self.offset();
        let mut var = None;
        if self.peek().is_some_and(|t| t.is_ident()) && self.at_punct_n(1, "=") {
            var = Some(self.ident("path variable")?);
            self.pos += 1;
        }
        let mut prefix = PathPrefix::None;
        if self.eat_kw("ANY") {
            if self.eat_kw("SHORTEST") {
                prefix = PathPrefix::AnyShortest;
            } else if self.eat_kw("CHEAPEST") {
                prefix = PathPrefix::AnyCheapest;
            } else if self.peek().is_some_and(|t| t.kind == TokKind::Num) {
                prefix = PathPrefix::AnyK(self.uint("path count")?);
            } else {
                prefix = PathPrefix::Any;
            }
        } else if self.eat_kw("ALL") {
            if self.eat_kw("SHORTEST") {
                prefix = PathPrefix::AllShortest;
            } else if self.eat_kw("CHEAPEST") {
                prefix = PathPrefix::AllCheapest;
            } else {
                prefix = PathPrefix::All;
            }
        } else if self.eat_kw("CHEAPEST") {
            prefix = PathPrefix::CheapestK(self.uint("path count")?);
        } else if self.eat_kw("SHORTEST") {
            let k = self.uint("path count")?;
            prefix = if self.eat_kw("GROUP") || self.eat_kw("GROUPS") {
                PathPrefix::ShortestKGroups(k)
            } else {
                PathPrefix::ShortestK(k)
            };
        }
        let mode = if self.eat_kw("WALK") {
            Some(PathMode::Walk)
        } else if self.eat_kw("TRAIL") {
            Some(PathMode::Trail)
        } else if self.eat_kw("SIMPLE") {
            Some(PathMode::Simple)
        } else if self.eat_kw("ACYCLIC") {
            Some(PathMode::Acyclic)
        } else {
            None
        };
        // <selector> [<mode>] [PATH | PATHS]
        if mode.is_some() || prefix != PathPrefix::None {
            let _ = self.eat_kw("PATH") || self.eat_kw("PATHS");
        }
        let mut nodes = vec![self.node()?];
        let mut edges = Vec::new();
        while self.at_punct("-") || self.at_punct("->") || self.at_punct("<") {
            edges.push(self.edge()?);
            nodes.push(self.node()?);
        }
        Ok(PathPattern { var, prefix, mode, nodes, edges, start })
    }

    fn labels(&mut self) -> PResult<Option<Vec<String>>> {
        if self.eat_punct(":") || self.eat_kw("IS") {
            let mut v = vec![self.ident("label")?];
            while self.eat_punct("|") {
                v.push(self.ident("label")?);
            }
            if self.at_punct("&") || self.at_punct("!") || self.at_punct("%") {
                return self.err("only label disjunction (A|B) is supported in label expressions");
            }
            Ok(Some(v))
        } else {
            Ok(None)
        }
    }

    fn element_var(&mut self) -> PResult<Option<String>> {
        // `[COST expr]`: COST starts a cost clause unless it is clearly a variable name.
        let cost_clause = self.at_cost_kw()
            && !(self.at_punct_n(1, ":") || self.at_punct_n(1, "]") || self.at_punct_n(1, ")"))
            && !self.peek_at(1).is_some_and(|t| t.is_kw("IS") || t.is_kw("WHERE"));
        if !cost_clause
            && self
                .peek()
                .is_some_and(|t| t.is_ident() && !(t.kind == TokKind::Ident && (t.is_kw("IS") || t.is_kw("WHERE"))))
        {
            Ok(Some(self.ident("variable")?))
        } else {
            Ok(None)
        }
    }

    fn node(&mut self) -> PResult<NodePattern> {
        let start = self.offset();
        if !self.at_punct("(") {
            return self.expected("'(' to start a vertex pattern");
        }
        self.pos += 1;
        let var = self.element_var()?;
        let labels = self.labels()?;
        let where_ = if self.eat_kw("WHERE") {
            Some(self.expr(&|p: &Parser, depth| depth == 0 && p.at_punct(")"))?)
        } else {
            None
        };
        if self.at_punct("{") {
            return self.err("property maps ({...}) in vertex patterns are not supported; use WHERE");
        }
        self.expect_punct(")")?;
        Ok(NodePattern { var, labels, where_, start })
    }

    /// `COST` keyword at depth 0 that is not a qualified column (`e.cost`).
    fn at_cost_kw(&self) -> bool {
        self.peek().is_some_and(|t| t.kind == TokKind::Ident && t.is_kw("COST"))
            && !(self.pos > 0 && self.toks[self.pos - 1].kind == TokKind::Punct && self.toks[self.pos - 1].text == ".")
            && !self.at_punct_n(1, ".")
    }

    #[allow(clippy::type_complexity)]
    fn edge_body(&mut self) -> PResult<(Option<String>, Option<Vec<String>>, Option<Expr>, Option<Expr>)> {
        // after '['
        let var = self.element_var()?;
        let labels = self.labels()?;
        let stop = |p: &Parser, depth| depth == 0 && (p.at_punct("]") || p.at_cost_kw());
        let where_ = if self.eat_kw("WHERE") { Some(self.expr(&stop)?) } else { None };
        let cost = if self.at_cost_kw() {
            self.pos += 1;
            Some(self.expr(&|p: &Parser, depth| depth == 0 && p.at_punct("]"))?)
        } else {
            None
        };
        self.expect_punct("]")?;
        Ok((var, labels, where_, cost))
    }

    fn edge(&mut self) -> PResult<EdgePattern> {
        let start = self.offset();
        let left_arrow = self.eat_punct("<");
        let (var, labels, where_, direction);
        let mut cost = None;
        if self.eat_punct("->") {
            // `->` or `<->` abbreviated
            var = None;
            labels = None;
            where_ = None;
            direction = if left_arrow { Direction::Both } else { Direction::Right };
        } else {
            self.expect_punct("-")?;
            if self.eat_punct("[") {
                let (v, l, w, c) = self.edge_body()?;
                cost = c;
                var = v;
                labels = l;
                where_ = w;
                let right = if self.eat_punct("->") {
                    true
                } else if self.eat_punct("-") {
                    false
                } else {
                    return self.expected("'->' or '-' after edge pattern");
                };
                direction = match (left_arrow, right) {
                    (false, true) => Direction::Right,
                    (true, false) => Direction::Left,
                    (false, false) => Direction::Any,
                    (true, true) => Direction::Both,
                };
            } else {
                // abbreviated `-` or `<-`
                var = None;
                labels = None;
                where_ = None;
                direction = if left_arrow { Direction::Left } else { Direction::Any };
            }
        }
        let mut quantifier = None;
        if self.eat_punct("*") {
            quantifier = Some(Quantifier { min: 0, max: None });
        } else if self.eat_punct("+") {
            quantifier = Some(Quantifier { min: 1, max: None });
        } else if self.at_punct("{") {
            self.pos += 1;
            let min = if self.at_punct(",") { 0 } else { self.uint("quantifier bound")? };
            let max = if self.eat_punct(",") {
                if self.at_punct("}") {
                    None
                } else {
                    Some(self.uint("quantifier bound")?)
                }
            } else {
                Some(min)
            };
            self.expect_punct("}")?;
            if let Some(m) = max {
                if m < min {
                    return Err(ParseError::new(
                        self.src,
                        start,
                        format!("quantifier upper bound {m} is smaller than lower bound {min}"),
                    ));
                }
            }
            quantifier = Some(Quantifier { min, max });
        }
        let optional = if self.peek().is_some_and(|t| t.kind == TokKind::Param && t.text == "?") {
            self.pos += 1;
            true
        } else {
            false
        };
        if optional && quantifier.is_some() {
            return self.err("an optional edge cannot be quantified");
        }
        Ok(EdgePattern { var, labels, where_, cost, direction, quantifier, optional, start })
    }
}

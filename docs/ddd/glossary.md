# Ubiquitous language

One term, one meaning. Code, docs, error messages and tests use these words. The context that owns each term is in brackets: **Cat** = Graph Catalog, **QL** = Query Language, **Plan** = Query Planning, **Trav** = Traversal, **Host** = SQLite Host Integration.

## Graph definition

| Term | Meaning | Code |
|--|--|--|
| **Property Graph** [Cat] | A named, persistent definition that lets existing tables be read as vertices and edges. It holds no data of its own. Aggregate root of the catalog. | `pgq_catalog::PropertyGraph` (alias `Graph`) |
| **Graph Name** [Cat] | Identifier of a property graph. Unique per database and compared case-insensitively. | `GraphName` |
| **Element Table** [Cat] | A vertex table or an edge table of a graph. | `VertexTable`, `EdgeTable` |
| **Vertex Table** [Cat] | A base table whose rows are vertices. It has a **Key** that edges reference. | `VertexTable` |
| **Edge Table** [Cat] | A base table whose rows are edges. It has a source and a destination **Endpoint**. | `EdgeTable` |
| **Element Name** [Cat] | Name of an element table inside a graph: the alias from `AS`, or else the base table name. Unique within a graph. | `ElementName` |
| **Base Table** [Cat] | The SQLite table (or view) an element table reads from, optionally qualified by schema. | `TableRef { schema: Option<SchemaName>, table: TableName }` |
| **Key** [Cat] | The columns that identify a vertex row. If it is a single `INTEGER PRIMARY KEY` it is a **Rowid Key**, and edges can use the FK value as the rowid without a join. | `VertexTable::key`, `key_is_rowid` |
| **Endpoint** [Cat] | One end of an edge table: the referenced vertex table, the FK columns in the edge table (**Source Key** / **Destination Key**), and the referenced columns in the vertex table. | `EdgeTable::{src, src_key, src_ref, dst, ...}` |
| **Label** [Cat] | A name that classifies elements. Each element table has exactly one label (default: the element name). Labels are unique within a graph. | `Label` |
| **Discriminator** / **Sub-label** [Cat] | `LABEL l IN col (a, b, ...)`: an integer bitmask column; bit *i* set means the row also carries sub-label *i*. | `Discriminator` |
| **Property** [Cat] | A named value of an element, exposed under a **Property Name** and backed by a column. | `Property { name: PropertyName, column: ColumnName }` |
| **Graph Definition** [Cat/QL] | The `CREATE PROPERTY GRAPH` statement as written (the DDL AST). Resolving it against the database schema yields a Property Graph. | `pgq_parser::CreateGraph` |
| **Schema** [Cat] | What the database says about tables: columns, declared types, primary and foreign keys. Read through the **Schema Introspector** port. | `SchemaIntrospector` |

## Queries

| Term | Meaning | Code |
|--|--|--|
| **Graph Query** [QL] | `[FROM GRAPH_TABLE (g] MATCH ... [COLUMNS (...)][)]`. | `GraphTableQuery` |
| **Pattern** / **Path Pattern** [QL] | A chain of node and edge patterns, optionally named by a **Path Variable** (`p = ...`). Comma-separated path patterns share variables. | `PathPattern` |
| **Node Pattern** / **Edge Pattern** [QL] | `(v:L WHERE ...)` and `-[e:L WHERE ...]->`. | `NodePattern`, `EdgePattern` |
| **Element Variable** [QL] | A name bound to a vertex or edge in a pattern (`v`, `e`). | `NodePattern::var` |
| **Label Expression** [QL] | `:A`, `:A|B`, `IS A`. A disjunction of labels. | `labels: Option<Vec<String>>` |
| **Direction** [QL] | `->` Right, `<-` Left, `-` Any, `<->` Both. | `Direction` |
| **Quantifier** [QL] | `{n}`, `{n,m}`, `{,m}`, `{n,}`, `*`, `+` on an edge: repeat the edge between `min` and `max` times (`max = None` is unbounded). An edge with a quantifier is a **Quantified Edge**. | `Quantifier` |
| **Path Selector** [QL] | `ANY SHORTEST`, `ALL SHORTEST`, `ANY`, `ANY k`, `SHORTEST k`, ...: which paths to keep per (source, destination) partition. | `PathPrefix` |
| **Path Mode** [QL/Trav] | Restriction on repetition: **WALK** (anything, default), **TRAIL** (no repeated edge), **ACYCLIC** (no repeated vertex), **SIMPLE** (no repeated vertex, except last = first). | `PathMode` (in both contexts; see context map) |
| **Columns Clause** [QL] | `COLUMNS (expr AS alias, ...)`: the result shape. | `ColumnItem` |
| **Expression** [QL] | A SQLite expression kept as a balanced token sequence; the planner rewrites variable references in it. | `Expr` |
| **Parse Error** [QL] | A syntax error with byte offset, line and column. | `ParseError` |

## Planning and execution

| Term | Meaning | Code |
|--|--|--|
| **Binding** [Plan] | Resolving each element variable to the element tables it can range over (labels, endpoint inference) and each property reference to a column. | `Binder` |
| **Table Combination** [Plan] | One choice of element table per variable. A pattern over label disjunctions expands into several combinations joined with `UNION ALL`. | `Combo` |
| **Query Plan** [Plan] | The output of planning: the generated SQL text and the **Result Columns**. Pure data; it does not execute anything. | `Plan` (target: `QueryPlan`) |
| **Result Column** [Plan] | Name of a column of the plan, and whether its value is JSON. | `ColumnInfo` |
| **Engine** [Plan] | Strategy for quantified edges: **cte** (`WITH RECURSIVE`), **csr** (native BFS via `pgq_bfs`), **auto** (cte if the upper bound is at most `cte_max_hops`, else csr). | `Engine` |
| **Planning Options** [Plan] | Engine plus limits (`cte_max_hops`, `max_combinations`). | `Options` |
| **Node Encoding** [Plan/Trav] | When a quantified edge spans several vertex tables, node ids are `rowid * K + table_index` (`K` = **id divisor**). | `id_div` |
| **Plan Error** [Plan] | A semantic error: unknown label, unknown property, unsupported feature, too many combinations. | `PlanError` |

## Traversal

| Term | Meaning | Code |
|--|--|--|
| **Adjacency** / **CSR** [Trav] | Compressed sparse row representation of an edge list: dense vertex indexes, offsets and targets. Immutable once built. | `Csr` |
| **Vertex Key** [Trav] | The external `i64` id of a vertex (rowid or encoded node id). The CSR maps it to a dense index. | `i64` at the API |
| **Edge Ordinal** [Trav] | Position of an edge in the input edge list. Path results report edges as ordinals; the host maps them back to edge rowids. | `usize` |
| **Searcher** [Trav] | A reusable search workspace over one CSR (visited marks, queues). Domain service for BFS, shortest walks, Dijkstra, enumeration. | `Searcher` |
| **Walk** [Trav] | A sequence of vertices and edges where repetition is allowed. **Walk semantics**: the default; a quantified edge returns one row per (source, destination) with the shortest qualifying length. | |
| **Shortest Walk** [Trav] | A walk of minimum length with length in `[min, max]`. Found by product-state BFS over (vertex, min(depth, min)). | `shortest_walks*` |
| **Cheapest Path** [Trav] | Minimum total edge weight (Dijkstra, non-negative weights). | `cheapest_path*` |

## Host integration

| Term | Meaning | Code |
|--|--|--|
| **Catalog Tables** [Host] | `_pgq_graph`, `_pgq_vertex`, `_pgq_edge`, `_pgq_label` in `main`: the persistent form of property graphs. Only the SQLite catalog repository touches them. | `SqliteGraphCatalogRepository` |
| **Connection State** [Host] | Per-connection engine setting, plan cache and CSR cache; lives exactly as long as the connection. | `ConnState` |
| **Data Version** [Host] | `(total_changes(), PRAGMA data_version, PRAGMA schema_version)`. A change means base data or schema changed. | `DataVersion` |
| **CSR Cache** [Host] | Per-connection cache of CSRs keyed by edge query; validated by Data Version, evicted by domain events. | `ConnState::csr` |
| **Plan Cache** [Host] | Per-connection cache of query plans keyed by (graph, query, engine); validated by `(schema_version, catalog rev)`, evicted by domain events. | `ConnState::plan` |
| **Catalog Revision** [Host] | Counter in `_pgq_meta` bumped by every catalog change; lets every connection detect DDL done elsewhere. | `validity()` |
| **SQL Surface** [Host] | The registered functions and virtual tables (`pgq_create_graph`, `graph_table_json`, `graph_table`, `pgq_bfs`, ...). | `interface::*` |
| **Panic Guard** [Host] | `catch_unwind` around every SQLite callback; a panic becomes an SQL error. | `guard` |

## Domain events

| Event | Raised by | Meaning | Reactions |
|--|--|--|--|
| **GraphCreated** `{ graph }` | Catalog service | A new graph was stored. | Invalidate plan cache entries for the name (a missing-graph error may have been cached), CSR cache of the connection. |
| **GraphReplaced** `{ graph }` | Catalog service | `CREATE OR REPLACE` overwrote a graph. | Same as above. |
| **GraphDropped** `{ graph }` | Catalog service | A graph was removed. | Same as above. |
| **DataChanged** `{ from, to: DataVersion }` | Data-change detector (host) | Base tables or schema changed since the last observation. | Invalidate CSR cache and plan cache of the connection. |

## Words we avoid

- "node" for a vertex in user-facing text: use **vertex** (node is fine inside the CSR, where it means dense index).
- "table" alone when element table vs. base table matters: say which.
- "graph" for the CSR: the CSR is an **adjacency**, the graph is the **property graph**.
- "catalog" for the in-memory model: the catalog is the persistent store; the model is the **property graph**.

# SQLitePGQ test report

Generated: 2027-01-01 15:55:44  
Reference: DuckDB 2.0.1 + duckpgq (community); brute-force path oracle `tests/pathoracle.py`  
Candidate: SQLite 3.55.0 + `target/release/libsqlitepgq.dylib` (pgq_version: 0.1.0)  
Corpus: `tests/corpus/{queries,paths,weighted}.pgq` (117 cases), each run under engines: `default`, `cte`, `csr`

**Summary `default`:** PASS: 73, PASS-BRUTE: 35, PASS-DOC: 9  
**Summary `cte`:** N/A-ENGINE: 11, PASS: 73, PASS-BRUTE: 24, PASS-DOC: 9  
**Summary `csr`:** PASS: 73, PASS-BRUTE: 35, PASS-DOC: 9  

Status legend: PASS = identical result sets with DuckPGQ (for `expect-error` cases: SQLite rejects the query); PASS-DOC/FAIL-DOC = DuckPGQ rejects the query, compared against documented or hand-computed rows (`-- expect:`); PASS-BRUTE/FAIL-BRUTE/ERROR-BRUTE = compared with the brute-force path oracle; N/A-ENGINE = documented engine limitation (e.g. unbounded k-walks are CSR-only); ERROR = SQLite raised; CRASH = the extension killed the process; REF-ERROR = no oracle (excluded).

| # | Case | Graph | Tags | default | cte | csr | Detail (first engine with a problem, else first engine) |
|--|--|--|--|--|--|--|--|
| 1 | `f01_jan_friends` | snb | fixed, label, element-where | PASS | PASS | PASS |  |
| 2 | `f02_all_edges` | snb | fixed, label | PASS | PASS | PASS |  |
| 3 | `f03_edge_properties` | snb | fixed, edge-props | PASS | PASS | PASS |  |
| 4 | `f04_pattern_where` | snb | fixed, where | PASS | PASS | PASS |  |
| 5 | `f05_edge_element_where` | snb | fixed, element-where, edge | PASS | PASS | PASS |  |
| 6 | `f06_two_hop_chain` | snb | fixed, chain | PASS | PASS | PASS |  |
| 7 | `f07_two_hop_comma` | snb | fixed, multi-pattern | PASS | PASS | PASS |  |
| 8 | `f08_left_directed` | snb | fixed, direction-left | PASS | PASS | PASS |  |
| 9 | `f09_any_direction` | snb | fixed, direction-any | PASS | PASS | PASS |  |
| 10 | `f10_both_directions` | snb | fixed, direction-both | PASS | PASS | PASS |  |
| 11 | `f11_anonymous_elements` | snb | fixed, anonymous | PASS | PASS | PASS |  |
| 12 | `f12_is_label` | snb | fixed, is-label | PASS | PASS | PASS |  |
| 13 | `f13_short_edge_arrow` | snb | fixed, anonymous, short-edge | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: ParserException: Parser Error: syntax error at or near "->") |
| 14 | `f14_vertex_only` | snb | vertex-only, element-where | PASS | PASS | PASS |  |
| 15 | `f15_column_expressions` | snb | fixed, expressions | PASS | PASS | PASS |  |
| 16 | `f16_triangle_cycle` | snb | fixed, cycle, chain | PASS | PASS | PASS |  |
| 17 | `f17_where_is_null` | snb | vertex-only, where, null | PASS | PASS | PASS |  |
| 18 | `f18_where_compare_vertices` | snb | fixed, where | PASS | PASS | PASS |  |
| 19 | `f19_shared_variable_fork` | snb | fixed, multi-pattern, where | PASS | PASS | PASS |  |
| 20 | `f20_where_or_in` | snb | fixed, where | PASS | PASS | PASS |  |
| 21 | `f21_no_columns_alias` | snb | fixed, column-naming | PASS | PASS | PASS |  |
| 22 | `q01_exact_two` | snb | quantifier, exact | PASS | PASS | PASS |  |
| 23 | `q02_range_1_3` | snb | quantifier, range | PASS | PASS | PASS |  |
| 24 | `q03_range_2_3_shortest` | snb | quantifier, range, any-shortest, path-length | PASS | PASS | PASS |  |
| 25 | `q04_shortest_plus` | snb | quantifier, plus, any-shortest, path-length | PASS | PASS | PASS |  |
| 26 | `q05_shortest_star` | snb | quantifier, star, any-shortest, zero-length | PASS | PASS | PASS |  |
| 27 | `q06_zero_zero` | snb | quantifier, zero-length | PASS | PASS | PASS |  |
| 28 | `q07_upto_two` | snb | quantifier, upper-only, zero-length | PASS | PASS | PASS |  |
| 29 | `q08_at_least_two` | snb | quantifier, lower-only, any-shortest | PASS | PASS | PASS |  |
| 30 | `q09_undirected_quantified` | snb | quantifier, direction-any | PASS | PASS | PASS |  |
| 31 | `q10_left_quantified` | snb | quantifier, direction-left | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: NotImplementedException: Not implemented Error: Cannot do shortest path for edge type MATCH_EDGE_LEFT) |
| 32 | `q11_quantified_edge_where` | snb | quantifier, plus, element-where, any-shortest | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: BinderException: Binder Error: Referenced table "k" not found!) |
| 33 | `q12_all_pairs_shortest` | snb | quantifier, plus, any-shortest, all-pairs | PASS | PASS | PASS |  |
| 34 | `q13_self_reach_via_cycle` | snb | quantifier, plus, cycle, any-shortest | PASS | PASS | PASS |  |
| 35 | `q14_isolated_star` | snb | quantifier, star, zero-length | PASS | PASS | PASS |  |
| 36 | `q15_path_length_case` | snb | quantifier, any-shortest, expressions | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: CatalogException: Catalog Error: Scalar Function with name path_length does not exist!) |
| 37 | `q16_bounded_no_shortest_pairs` | snb | quantifier, range, all-pairs | PASS | PASS | PASS |  |
| 38 | `q17_quantified_then_fixed` | snb | quantifier, chain | PASS | PASS | PASS |  |
| 39 | `s01_anonymous_to_university` | school | fixed, anonymous, label-inference | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: BinderException: Binder Error: Vertex pattern () has no label and property graph school has 2 vertex tables (Stu) |
| 40 | `s02_label_disjunction` | school | fixed, label-disjunction | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: ParserException: Parser Error: syntax error at or near "\|") |
| 41 | `s03_cross_table_edge` | school | fixed, multi-table | PASS | PASS | PASS |  |
| 42 | `s04_shortest_2_3` | school | quantifier, range, any-shortest, path-length | PASS | PASS | PASS |  |
| 43 | `s05_shortest_since_filter` | school | quantifier, plus, element-where, any-shortest | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: BinderException: Binder Error: Referenced table "k" not found!) |
| 44 | `s06_shortest_case_cost` | school | quantifier, plus, any-shortest, expressions | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: CatalogException: Catalog Error: Scalar Function with name path_length does not exist!) |
| 45 | `s07_undirected_two_table_quantified` | school | quantifier, direction-any, multi-table | PASS | PASS | PASS |  |
| 46 | `s08_optional_edge` | school | optional | PASS | PASS | PASS |  |
| 47 | `s09_unlabeled_vertex_inference` | school | fixed, label-inference | PASS-DOC | PASS-DOC | PASS-DOC | oracle: documented/hand-computed rows (DuckDB: BinderException: Binder Error: Vertex pattern (u) has no label and property graph school has 2 vertex tables (St) |
| 48 | `s10_edge_since_columns` | school | fixed, edge-props, where | PASS | PASS | PASS |  |
| 49 | `s11_anonymous_labeled_mid` | school | fixed, anonymous, multi-table | PASS | PASS | PASS |  |
| 50 | `s12_left_cross_table` | school | fixed, direction-left, multi-table | PASS | PASS | PASS |  |
| 51 | `q18_shortest_plus_case_sub` | snb | quantifier, plus, any-shortest, expressions | PASS | PASS | PASS |  |
| 52 | `q19_exact_three_undirected` | snb | quantifier, exact, direction-any | PASS | PASS | PASS |  |
| 53 | `e01_quote_in_literal` | snb | vertex-only, quoting | PASS | PASS | PASS |  |
| 54 | `e02_case_insensitive_labels` | snb | fixed, case-insensitive | PASS | PASS | PASS |  |
| 55 | `e03_null_equality_excluded` | snb | fixed, where, null | PASS | PASS | PASS |  |
| 56 | `e04_where_like_between` | snb | fixed, where | PASS | PASS | PASS |  |
| 57 | `x01_unknown_label` | snb | error | PASS | PASS | PASS | SQLite error: OperationalError: label Robot does not exist in property graph snb (vertex labels: Person); DuckPGQ also errors |
| 58 | `x02_unknown_property` | snb | error | PASS | PASS | PASS | SQLite error: OperationalError: property b.shoeSize is never registered: element b (label Person) exports properties id, firstName, lastName, age, city; DuckPGQ also errors |
| 59 | `x03_syntax_error` | snb | error | PASS | PASS | PASS | SQLite error: OperationalError: syntax error at line 1, column 26: expected ']', found '->'; DuckPGQ also errors |
| 60 | `x04_unbounded_without_shortest` | snb | extension, quantifier, plus | PASS | PASS | PASS |  |
| 61 | `x07_unbounded_star_without_shortest` | rnd | extension, quantifier, star | PASS | PASS | PASS |  |
| 62 | `x05_unbound_variable` | snb | error | PASS | PASS | PASS | SQLite error: OperationalError: sqlitepgq: generated SQL failed to prepare: no such column: z.id; DuckPGQ also errors |
| 63 | `x06_float_bound` | snb | error, quantifier | PASS | PASS | PASS | SQLite error: OperationalError: syntax error at line 1, column 30: quantifier bound must be an unsigned integer, got 1.5; note: DuckPGQ accepts it (18 rows) |
| 64 | `r01_all_links` | rnd | fixed, multigraph, self-loop | PASS | PASS | PASS |  |
| 65 | `r02_two_hop_multiset` | rnd | fixed, chain, multigraph | PASS | PASS | PASS |  |
| 66 | `r03_undirected_self_loops` | rnd | fixed, direction-any, self-loop | PASS | PASS | PASS |  |
| 67 | `r04_triangles` | rnd | fixed, cycle | PASS | PASS | PASS |  |
| 68 | `r05_pairs_1_3` | rnd | quantifier, range, all-pairs | PASS | PASS | PASS |  |
| 69 | `r06_all_pairs_shortest` | rnd | quantifier, plus, any-shortest, all-pairs | PASS | PASS | PASS |  |
| 70 | `r07_undirected_shortest_star` | rnd | quantifier, star, direction-any, any-shortest | PASS | PASS | PASS |  |
| 71 | `r08_shortest_2_4` | rnd | quantifier, range, any-shortest | PASS | PASS | PASS |  |
| 72 | `r09_exact_2_undirected_pairs` | rnd | quantifier, exact, direction-any | PASS | PASS | PASS |  |
| 73 | `r10_shortest_then_filter_columns` | rnd | quantifier, plus, any-shortest, where | PASS | PASS | PASS |  |
| 74 | `p01_all_shortest_jan` | snb | all-shortest, plus | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 10 rows, sqlite 10 rows (DuckPGQ: Not implemented Error: ALL SHORTEST has not been implemented yet.) |
| 75 | `p02_all_shortest_ties_weighted` | wgraph | all-shortest, ties, parallel-edges | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 15 rows, sqlite 15 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 76 | `p03_all_shortest_undirected` | snb | all-shortest, direction-any, bounded | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 16 rows, sqlite 16 rows (DuckPGQ: Not implemented Error: ALL SHORTEST has not been implemented yet.) |
| 77 | `p04_all_shortest_rnd_pairs` | rnd | all-shortest, all-pairs, multigraph | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 833 rows, sqlite 833 rows (DuckPGQ: Not implemented Error: ALL SHORTEST has not been implemented yet.) |
| 78 | `p05_all_shortest_min2` | wgraph | all-shortest, lower-bound | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 14 rows, sqlite 14 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 79 | `p06_shortest_2` | snb | shortest-k | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 14 rows, sqlite 14 rows (DuckPGQ: Not implemented Error: TopK has not been implemented yet.) |
| 80 | `p07_shortest_3_weighted` | wgraph | shortest-k, cycle | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 36 rows, sqlite 36 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 81 | `p08_shortest_1_eq_any_shortest` | snb | shortest-k | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 35 rows, sqlite 35 rows (DuckPGQ: Not implemented Error: TopK has not been implemented yet.) |
| 82 | `p09_shortest_2_trail` | wgraph | shortest-k, trail | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 24 rows, sqlite 24 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 83 | `p10_any_2` | snb | any-k | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 14 rows, sqlite 14 rows (DuckPGQ: Parser Error: syntax error at or near "2") |
| 84 | `p11_any_acyclic` | wgraph | any, acyclic | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 11 rows, sqlite 11 rows (DuckPGQ: Parser Error: syntax error at or near "ACYCLIC") |
| 85 | `p12_any_3_simple_undirected` | snb | any-k, simple, direction-any | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 21 rows, sqlite 21 rows (DuckPGQ: Parser Error: syntax error at or near "3") |
| 86 | `p13_trail_all` | wgraph | trail, all-paths | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 50 rows, sqlite 50 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 87 | `p14_acyclic_all` | snb | acyclic, all-paths | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 14 rows, sqlite 14 rows (DuckPGQ: Not implemented Error: Path modes other than WALK have not been implemented yet.) |
| 88 | `p15_simple_all_cycles` | snb | simple, all-paths, cycle | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 62 rows, sqlite 62 rows (DuckPGQ: Not implemented Error: Path modes other than WALK have not been implemented yet.) |
| 89 | `p16_trail_undirected_bounded` | school | trail, direction-any | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 8 rows, sqlite 8 rows (DuckPGQ: Not implemented Error: Path modes other than WALK have not been implemented yet.) |
| 90 | `p17_acyclic_edge_where` | wgraph | acyclic, element-where | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 13 rows, sqlite 13 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 91 | `p18_trail_rnd_bounded` | rnd | trail, multigraph, self-loop | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 165 rows, sqlite 165 rows (DuckPGQ: Not implemented Error: Path modes other than WALK have not been implemented yet.) |
| 92 | `p19_any_shortest_trail` | wgraph | any-shortest, trail, lower-bound | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 1 rows, sqlite 1 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 93 | `p20_all_shortest_acyclic_min` | snb | all-shortest, acyclic, lower-bound | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 7 rows, sqlite 7 rows (DuckPGQ: Not implemented Error: ALL SHORTEST has not been implemented yet.) |
| 94 | `p21_walk_explicit_pairs` | snb | walk, pairs | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 7 rows, sqlite 7 rows (DuckPGQ accepts it) |
| 95 | `w01_any_cheapest_plus` | wgraph | cheapest, any-cheapest, unbounded | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 12 rows, sqlite 12 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 96 | `w02_all_cheapest_ties` | wgraph | cheapest, all-cheapest, ties, zero-weight | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 14 rows, sqlite 14 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 97 | `w03_cheapest_3_bounded` | wgraph | cheapest, cheapest-k | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 34 rows, sqlite 34 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 98 | `w04_override_cost_toll` | wgraph | cheapest, cost-override, zero-weight | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 12 rows, sqlite 12 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 99 | `w05_all_cheapest_toll_bounded` | wgraph | cheapest, all-cheapest, cost-override, self-loop | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 31 rows, sqlite 31 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 100 | `w06_cheapest_edge_where` | wgraph | cheapest, element-where | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 12 rows, sqlite 12 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 101 | `w07_cost_expression_override` | wgraph | cheapest, cost-override, expressions | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 12 rows, sqlite 12 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 102 | `w08_all_shortest_with_cost` | wgraph | all-shortest, path-cost | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 15 rows, sqlite 15 rows (DuckPGQ: Binder Error: Property graph wgraph does not exist) |
| 103 | `w09_any_cheapest_trail` | wgraph | cheapest, trail | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 1 rows, sqlite 1 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 104 | `w10_cheapest_undirected` | wgraph | cheapest, direction-any | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 9 rows, sqlite 9 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 105 | `w11_cheapest_star_isolated` | wgraph | cheapest, star, zero-length | PASS-BRUTE | N/A-ENGINE | PASS-BRUTE | oracle 3 rows, sqlite 3 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 106 | `w12_all_cheapest_acyclic` | wgraph | cheapest, all-cheapest, acyclic | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 12 rows, sqlite 12 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 107 | `w13_shortest_2_groups` | wgraph | shortest-k-groups | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 30 rows, sqlite 30 rows (DuckPGQ: Parser Error: syntax error at or near "GROUPS") |
| 108 | `w14_cheapest_2_trail_unbounded` | wgraph | cheapest-k, trail | PASS-BRUTE | PASS-BRUTE | PASS-BRUTE | oracle 24 rows, sqlite 24 rows (DuckPGQ: Parser Error: syntax error at or near "CHEAPEST") |
| 109 | `x10_path_cost_without_cost` | snb | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: edge table Person_knows_person has no COST column: declare one in CREATE PROPERTY GRAPH (... COST col) or write -[k COST expr]->; DuckPGQ also errors |
| 110 | `x11_negative_cost` | wgraph | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: pgq: edge cost must be finite and >= 0 (got -2); DuckPGQ also errors |
| 111 | `x12_null_cost` | wgraph | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: pgq: edge cost is NULL; DuckPGQ also errors |
| 112 | `x13_shortest_zero` | snb | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: the path count of a selector must be at least 1; DuckPGQ also errors |
| 113 | `x14_all_cheapest_zero_cycle_infinite` | wgraph | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: pgq: path result limit of 1000000 paths per source exceeded; raise it with pgq_config('max_paths', n) or bound the query; DuckPGQ also errors |
| 114 | `x15_two_quantified_with_selector` | snb | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: a path pattern with a path selector or mode (SHORTEST 2 WALK) may contain at most one quantified edge; DuckPGQ also errors |
| 115 | `x16_all_walk_unbounded` | snb | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: pgq: unsupported path query: WALK with ALL paths and no upper length bound is infinite; DuckPGQ also errors |
| 116 | `x17_cheapest_without_cost` | snb | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: edge table Person_knows_person has no COST column: declare one in CREATE PROPERTY GRAPH (... COST col) or write -[k COST expr]->; DuckPGQ also errors |
| 117 | `x18_max_paths_exceeded` | rnd | error, phase2 | PASS | PASS | PASS | SQLite error: OperationalError: pgq: path result limit of 1000000 paths per source exceeded; raise it with pgq_config('max_paths', n) or bound the query; DuckPGQ also errors |

## Robustness checks (`tests/robustness.py`)

| Check | Status | Detail |
|--|--|--|
| `mut1:q04_shortest_plus` | PASS |  |
| `mut1:q05_shortest_star` | PASS |  |
| `mut1:q12_all_pairs_shortest` | PASS |  |
| `mut1:q16_bounded_no_shortest_pairs` | PASS |  |
| `mut1:f02_all_edges` | PASS |  |
| `mut1:r06_all_pairs_shortest` | PASS |  |
| `mut1:r05_pairs_1_3` | PASS |  |
| `mut1:x04_unbounded_without_shortest` | PASS |  |
| `mut2:q04_shortest_plus` | PASS |  |
| `mut2:q05_shortest_star` | PASS |  |
| `mut2:q12_all_pairs_shortest` | PASS |  |
| `mut2:q16_bounded_no_shortest_pairs` | PASS |  |
| `mut2:f02_all_edges` | PASS |  |
| `mut2:r06_all_pairs_shortest` | PASS |  |
| `mut2:r05_pairs_1_3` | PASS |  |
| `mut2:x04_unbounded_without_shortest` | PASS |  |
| `mut3:q04_shortest_plus` | PASS |  |
| `mut3:q05_shortest_star` | PASS |  |
| `mut3:q12_all_pairs_shortest` | PASS |  |
| `mut3:q16_bounded_no_shortest_pairs` | PASS |  |
| `mut3:f02_all_edges` | PASS |  |
| `mut3:r06_all_pairs_shortest` | PASS |  |
| `mut3:r05_pairs_1_3` | PASS |  |
| `mut3:x04_unbounded_without_shortest` | PASS |  |
| `mut4:q04_shortest_plus` | PASS |  |
| `mut4:q05_shortest_star` | PASS |  |
| `mut4:q12_all_pairs_shortest` | PASS |  |
| `mut4:q16_bounded_no_shortest_pairs` | PASS |  |
| `mut4:f02_all_edges` | PASS |  |
| `mut4:r06_all_pairs_shortest` | PASS |  |
| `mut4:r05_pairs_1_3` | PASS |  |
| `mut4:x04_unbounded_without_shortest` | PASS |  |
| `mut5:q04_shortest_plus` | PASS |  |
| `mut5:q05_shortest_star` | PASS |  |
| `mut5:q12_all_pairs_shortest` | PASS |  |
| `mut5:q16_bounded_no_shortest_pairs` | PASS |  |
| `mut5:f02_all_edges` | PASS |  |
| `mut5:r06_all_pairs_shortest` | PASS |  |
| `mut5:r05_pairs_1_3` | PASS |  |
| `mut5:x04_unbounded_without_shortest` | PASS |  |
| `vtab_variant_b` | PASS | [('Ali',), ('Bryn',), ('Hans',), ('Otto',)] |
| `pgq_to_sql_executes` | PASS | generated SQL runs, 13 rows |
| `unknown_graph_errors` | PASS | error as expected: property graph nope does not exist (existing graphs: rnd, school, snb, wgraph) |
| `drop_and_recreate` | PASS | 4 |
| `duplicate_graph_errors` | PASS | error as expected: property graph school already exists |
| `ddl_missing_table_errors` | PASS | error as expected: table NoSuchTable does not exist |
| `pgq_graphs_view` | PASS | [('rnd', '["Node"]', '["Link"]', '["N","L"]', 'CREATE PROPERTY GRAPH rnd\nVERTEX TABLES (Node LABEL N)\nEDGE TABLES (\n  Link SOURCE KEY (s) REFERENCES Node (id)\n       DESTINATION KEY (d) REFERENCES |

Parser/planner fuzz: 2000 mutated queries -> 18 ran, 1982 clean errors, **0 crashes**.

## Phase-2 robustness (`tests/robustness2.py`)

Plan cache invalidation, streaming / early stop, per-connection engine isolation. Each check runs in its own process. PENDING = an API the check needs does not exist yet.

**Summary:** PASS: 46

| Check | Status | Time | Detail |
|--|--|--|--|
| `cache_hits_counted` | PASS | 0.0s | {'csr_edges': 0, 'csr_graphs': 0, 'engine': 'auto', 'hits': 0, 'max_paths': 1000000, 'misses': 0, 'plans': 0} -> {'csr_edges': 0, 'csr_graphs': 0, 'engine': 'auto', 'hits': 4, 'max_paths': 1000000, 'misses': 1, 'plans': 1} |
| `cache_replace_graph_other_edge_table` | PASS | 0.0s | plans follow CREATE OR REPLACE |
| `cache_replace_graph_label_change` | PASS | 0.0s | error as expected: edge label K does not exist in property graph g (edge labels: Other) |
| `cache_drop_graph` | PASS | 0.0s | error as expected: property graph g does not exist |
| `cache_alter_add_column_redefine` | PASS | 0.0s | [{'b': 2, 'age': 7}] |
| `cache_alter_add_column_no_redefine` | PASS | 0.0s | error (acceptable): property b.age is never registered: element b (label P) exports properties id, name |
| `cache_rename_column` | PASS | 0.0s | error as expected: sqlitepgq: generated SQL failed to prepare: no such column: b.name
SELECT json_object('n', "n") FROM (
SELECT "b"."name" AS "n"
FROM "p" AS "a",
     "e1" AS "k",
     "p" AS "b"
WHERE ("a"."id" = 1) AND ("k"."s" = "a"."id" AND "k"."d" = "b"."id")
) |
| `cache_drop_base_table` | PASS | 0.0s | both queries error |
| `cache_recreate_base_table_different_data` | PASS | 0.0s | [2, 3, 4] -> [3] |
| `cache_clear_then_correct` | PASS | 0.0s | {'csr_edges': 0, 'csr_graphs': 0, 'engine': 'auto', 'hits': 0, 'max_paths': 1000000, 'misses': 0, 'plans': 0} |
| `cache_same_name_two_databases` | PASS | 0.0s | separate caches per database |
| `cache_data_change_same_conn[cte]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] -> [2] |
| `cache_data_change_other_conn[cte]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] -> [1, 4] -> (other DDL) [3, 4] |
| `cache_data_change_in_transaction[cte]` | PASS | 0.0s | in txn [1, 2, 3, 4], after rollback [2, 3, 4] |
| `stream_limit_quantified[cte]` | PASS | 0.3s | INFO (cte materialises by design): LIMIT 5 115 ms vs full 149 ms (125784 rows) |
| `stream_large_quantified_count[cte]` | PASS | 0.1s | 11038 pairs == recursive CTE |
| `stream_modify_while_open[cte]` | PASS | 0.1s | no crash; open cursor yielded 27058 rows; fresh query 27010 == join |
| `cache_data_change_same_conn[csr]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] -> [2] |
| `cache_data_change_other_conn[csr]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] -> [1, 4] -> (other DDL) [3, 4] |
| `cache_data_change_in_transaction[csr]` | PASS | 0.0s | in txn [1, 2, 3, 4], after rollback [2, 3, 4] |
| `stream_limit_quantified[csr]` | PASS | 0.1s | all-pairs LIMIT 5: 3 ms (single source full: 1 ms) |
| `stream_large_quantified_count[csr]` | PASS | 0.1s | 11038 pairs == recursive CTE |
| `stream_modify_while_open[csr]` | PASS | 0.1s | no crash; open cursor yielded 27058 rows; fresh query 27010 == join |
| `stream_limit_fixed` | PASS | 0.1s | full 108000 rows 44 ms, LIMIT 10 0.1 ms |
| `stream_vtab_limit` | PASS | 0.1s | vtab full 37 ms, LIMIT 3 0.1 ms |
| `stream_large_full_result` | PASS | 0.1s | 108000 rows == plain join |
| `stream_early_stop_reuse` | PASS | 0.1s | connection reusable after abandoned cursors |
| `stream_interleaved_cursors` | PASS | 0.1s | interleaved 600 + 9000 rows |
| `stream_nested_in_join` | PASS | 0.0s | 120 rows in correlated join |
| `stream_max_paths_limit` | PASS | 0.0s | error as expected: pgq: path result limit of 2 paths per source exceeded; raise it with pgq_config('max_paths', n) or b |
| `engine_two_connections` | PASS | 0.0s | cte / csr / auto isolated; pgq_to_sql differs; results equal |
| `engine_config_api` | PASS | 0.0s | pgq_config per connection; invalid values rejected |
| `engine_threads` | PASS | 0.1s | 5 threads x 150 iterations, engines stable |
| `engine_env_seed` | PASS | 0.1s | SQLITEPGQ_ENGINE seeds new connections only |
| `engine_per_query_override` | PASS | 0.0s | third argument does not change the connection engine |
| `safe_literal_is_not_sql` | PASS | 0.0s | literal kept, no rows deleted |
| `safe_bfs_rejects_writes` | PASS | 0.0s | error as expected: pgq: the edge query must be read-only |
| `safe_self_reference` | PASS | 0.0s | error as expected: pgq: graph queries are nested more than 16 levels deep (does a graph_table read itself?) |
| `safe_busy_leaves_no_transaction` | PASS | 0.0s | error as expected: database is locked |
| `safe_view_needs_direct_use` | PASS | 0.0s | error as expected: unsafe use of virtual table "f" |
| `cache_attached_database[cte]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] |
| `cache_attached_database[csr]` | PASS | 0.0s | [2, 3, 4] -> [1, 2, 3, 4] |
| `vtab_filters_keep_rows` | PASS | 0.0s | 13 filters match a plain table |
| `negative_rowids_multi_table` | PASS | 0.0s | same paths under cte and csr |
| `bind_parameters_rejected` | PASS | 0.0s | error as expected: bind parameter :x is not supported inside a graph query; use a literal, or filter the result outside |
| `argument_edge_cases` | PASS | 0.0s | error as expected: pgq: max_len 4294967296 is too large |

## Phase-2 fuzzing (`tests/fuzz2.py`)

3000 generated queries (seed 11; 80% grammar-generated and checked against the oracle / expected errors, 20% byte-mutated, crash check only), alternating engines cte / csr.

**Result:** cte-limitation: 133, error-allowed: 27, expected-error: 254, match: 1828, mutated-error: 626, mutated-ok: 7, oracle-skip: 75, resource-cap: 4, unchecked-ok: 46


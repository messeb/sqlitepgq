#!/usr/bin/env python3
"""Brute-force path oracle for path selectors / path modes / cheapest paths that DuckPGQ does not implement.

A case carries a JSON spec (header `-- spec:`) describing the pattern, so no PGQ parser is needed:

  {"v": "City", "key": "id",                 vertex table (single vertex table graphs) and key column
   "src": "id = 1", "dst": "1",              SQL filters on the vertex table for the two endpoints
   "e": "Road", "es": "src", "ed": "dst",    edge table and its key columns
   "ew": "w < 5",                            optional SQL filter applied to every edge
   "dir": "out" | "in" | "any",
   "min": 1, "max": 4 | null,                quantifier bounds (null = unbounded)
   "mode": "WALK" | "TRAIL" | "ACYCLIC" | "SIMPLE",
   "sel": "ALL" | "ANY SHORTEST" | "ALL SHORTEST" | "SHORTEST k" | "SHORTEST k GROUPS" | "ANY k" | "ANY" |
          "ANY CHEAPEST" | "ALL CHEAPEST" | "CHEAPEST k" | "PAIRS",
   "k": 2,                                   for SHORTEST k / ANY k
   "cost": "w"}                              edge cost column for CHEAPEST / path cost output

The query's COLUMNS must use these aliases (any subset, `a` and `b` required):
  a = source key, b = destination key, len = path_length(p), cost = path cost,
  v = vertices(p) (JSON rowid list), e = edges(p) (JSON rowid list)

Selector semantics (SQL/PGQ, partitioned per (source, destination)):
  ALL          every path satisfying the mode (bag, one row per path)        -> exact multiset
  ALL SHORTEST every path of minimal length                                  -> exact multiset
  ANY SHORTEST one path of minimal length                                    -> exact (a,b,len), path validated
  SHORTEST k   the k shortest paths (ties broken arbitrarily)                -> multiset of lengths exact, paths validated
  ANY k / ANY  k (1) arbitrary qualifying paths                              -> count exact, paths validated
  SHORTEST k GROUPS  all paths whose length is among the k smallest lengths  -> exact multiset
  ANY CHEAPEST one path of minimal total cost                                -> exact (a,b,cost), path validated
  ALL CHEAPEST every path of minimal total cost                              -> exact multiset
  CHEAPEST k   the k cheapest paths                                          -> multiset of costs exact, paths validated
  PAIRS        no selector with WALK: one row per pair, shortest length      -> exact (a,b,len)
"""
import heapq
import json
import os
from collections import defaultdict


# memory guards: the oracle is pure Python and a few million paths cost GBs of RSS
MAX_ORACLE_PATHS = int(os.environ.get("PGQ_ORACLE_MAX_PATHS", "200000"))
MAX_ORACLE_STEPS = int(os.environ.get("PGQ_ORACLE_MAX_STEPS", "3000000"))


class OracleBudget(Exception):
    pass


class Graph:
    def __init__(self, con, spec):
        self.spec = spec
        v, key = spec["v"], spec.get("key", "id")
        self.key_of = {}   # vertex rowid -> key
        self.row_of = {}   # key -> vertex rowid
        for rid, k in con.execute(f"SELECT rowid, {key} FROM {v}"):
            self.key_of[rid], self.row_of[k] = k, rid
        self.src = [self.row_of[k] for (k,) in con.execute(f"SELECT {key} FROM {v} WHERE {spec.get('src', '1')}")]
        self.dst = {self.row_of[k] for (k,) in con.execute(f"SELECT {key} FROM {v} WHERE {spec.get('dst', '1')}")}
        cost = spec.get("cost") or "0"
        ew = spec.get("ew", "1")
        self.adj = defaultdict(list)   # vertex rowid -> [(edge rowid, next vertex rowid, cost)]
        self.edge = {}
        for erid, s, d, c in con.execute(f"SELECT rowid, {spec['es']}, {spec['ed']}, {cost} FROM {spec['e']} WHERE {ew}"):
            s, d = self.row_of[s], self.row_of[d]
            self.edge[erid] = (s, d, c)
            if spec["dir"] in ("out", "any"):
                self.adj[s].append((erid, d, c))
            if spec["dir"] in ("in", "any") and not (spec["dir"] == "any" and s == d):
                self.adj[d].append((erid, s, c))
        self.nv, self.ne = len(self.key_of), len(self.edge)

    # --------------------------------------------------------------- enumeration
    def mode_ok_extend(self, vs, es, nxt, erid):
        mode = self.spec.get("mode", "WALK")
        if mode == "TRAIL":
            return erid not in es
        if mode == "ACYCLIC":
            return nxt not in vs
        if mode == "SIMPLE":
            # no repeated vertex, except that the last may equal the first (closing the cycle)
            return nxt not in vs or (nxt == vs[0] and vs.count(nxt) == 1)
        return True

    def enumerate(self, cap, cost_bound=None):
        """All paths from the sources with min <= len <= cap (and cost <= cost_bound) that satisfy the mode."""
        lo = self.spec.get("min", 1)
        mode = self.spec.get("mode", "WALK")
        dd = self.dist_to_dst()
        out = []
        steps = [0]
        for s in self.src:
            stack = [([s], [], 0)]
            while stack:
                vs, es, c = stack.pop()
                n = len(es)
                if n >= lo and vs[-1] in self.dst:
                    out.append((vs, es, c))
                    if len(out) > MAX_ORACLE_PATHS:
                        raise OracleBudget(f"oracle path budget of {MAX_ORACLE_PATHS} exceeded")
                steps[0] += 1
                if steps[0] > MAX_ORACLE_STEPS:
                    raise OracleBudget(f"oracle step budget of {MAX_ORACLE_STEPS} exceeded")
                if n == cap or (cost_bound is not None and c > cost_bound + 1e-9):
                    continue
                if mode == "SIMPLE" and n > 0 and vs[-1] == vs[0]:
                    continue  # a closed simple cycle cannot be extended
                for erid, nxt, ec in self.adj[vs[-1]]:
                    if n + 1 + dd.get(nxt, 10 ** 9) > cap:
                        continue
                    if cost_bound is not None and c + (ec or 0) > cost_bound + 1e-9:
                        continue
                    if self.mode_ok_extend(vs, es, nxt, erid):
                        stack.append((vs + [nxt], es + [erid], c + (ec or 0)))
        return out

    def dist_to_dst(self):
        """Hop distance from every vertex to the nearest destination (reverse BFS), for pruning."""
        if hasattr(self, "_dd"):
            return self._dd
        radj = defaultdict(list)
        for v, lst in self.adj.items():
            for _, nxt, _ in lst:
                radj[nxt].append(v)
        dd = {v: 0 for v in self.dst}
        frontier = list(self.dst)
        while frontier:
            nf = []
            for v in frontier:
                for u in radj[v]:
                    if u not in dd:
                        dd[u] = dd[v] + 1
                        nf.append(u)
            frontier = nf
        self._dd = dd
        return dd

    def min_lengths(self):
        """Shortest walk length per (source, destination) honouring the lower bound (product-state BFS)."""
        lo, hi = self.spec.get("min", 1), self.spec.get("max")
        res = {}
        for s in self.src:
            seen = {(s, 0)}
            frontier, n = [s], 0
            while frontier and (hi is None or n <= hi):
                for v in frontier:
                    if n >= lo and v in self.dst and (s, v) not in res:
                        res[(s, v)] = n
                nf = []
                for v in frontier:
                    for _, nxt, _ in self.adj[v]:
                        st = (nxt, min(n + 1, lo))
                        if st not in seen:
                            seen.add(st)
                            nf.append(nxt)
                frontier, n = nf, n + 1
        return res

    def cap(self):
        hi = self.spec.get("max")
        mode = self.spec.get("mode", "WALK")
        lo = self.spec.get("min", 1)
        natural = {"TRAIL": self.ne, "ACYCLIC": self.nv - 1, "SIMPLE": self.nv}.get(mode)
        if hi is not None:
            return hi if natural is None else min(hi, natural)
        if natural is not None:
            return natural
        sel = self.spec["sel"]
        if sel in ("ALL",):
            raise ValueError("unbounded WALK without selector is infinite")
        # shortest walks with a lower bound are found within lo + |V| steps; k-shortest need a bit more
        return lo + self.nv + self.spec.get("k", 1) + 1

    def cheapest(self):
        """Product-state Dijkstra over (vertex, min(len, lo)); WALK only, non-negative weights."""
        lo, hi = self.spec.get("min", 1), self.spec.get("max")
        res = {}
        for s in self.src:
            best = {}
            pq = [(0.0, 0, s, (s,), ())]
            while pq:
                c, n, v, vs, es = heapq.heappop(pq)
                st = (v, min(n, lo)) if hi is None else (v, n)
                if st in best:
                    continue
                best[st] = c
                if n >= lo and v in self.dst and (s, v) not in res:
                    res[(s, v)] = (c, list(vs), list(es))
                if hi is not None and n == hi:
                    continue
                for erid, nxt, ec in self.adj[v]:
                    heapq.heappush(pq, (c + ec, n + 1, nxt, vs + (nxt,), es + (erid,)))
        return res

    # --------------------------------------------------------------- validation
    def validate(self, row):
        """Check that a returned path exists, connects a->b, satisfies the bounds, mode and reported length/cost."""
        errs = []
        a, b = self.row_of.get(row["a"]), self.row_of.get(row["b"])
        if "v" not in row and "e" not in row:
            return errs
        vs = json.loads(row["v"]) if isinstance(row.get("v"), str) else row.get("v")
        es = json.loads(row["e"]) if isinstance(row.get("e"), str) else row.get("e")
        if es is None:
            return errs
        lo, hi = self.spec.get("min", 1), self.spec.get("max")
        if len(es) < lo or (hi is not None and len(es) > hi):
            errs.append(f"length {len(es)} outside bounds")
        if "len" in row and row["len"] != len(es):
            errs.append(f"path_length {row['len']} != len(edges) {len(es)}")
        if vs is not None and len(vs) != len(es) + 1:
            errs.append("len(vertices) != len(edges)+1")
        cur, cost = a, 0
        for i, erid in enumerate(es):
            if erid not in self.edge:
                errs.append(f"edge rowid {erid} unknown or filtered out")
                return errs
            s, d, c = self.edge[erid]
            d_ = self.spec["dir"]
            if d_ == "out" and s == cur:
                cur = d
            elif d_ == "in" and d == cur:
                cur = s
            elif d_ == "any" and s == cur:
                cur = d
            elif d_ == "any" and d == cur:
                cur = s
            else:
                errs.append(f"edge {erid} does not continue the path at vertex rowid {cur}")
                return errs
            cost += c or 0
            if vs is not None and vs[i + 1] != cur:
                errs.append(f"vertices[{i+1}]={vs[i+1]} but edge leads to {cur}")
        if cur != b:
            errs.append(f"path ends at rowid {cur}, row says b={row['b']}")
        if vs is not None and vs[0] != a:
            errs.append("path does not start at a")
        mode = self.spec.get("mode", "WALK")
        seq = vs if vs is not None else None
        if mode == "TRAIL" and len(set(es)) != len(es):
            errs.append("TRAIL repeats an edge")
        if seq and mode == "ACYCLIC" and len(set(seq)) != len(seq):
            errs.append("ACYCLIC repeats a vertex")
        if seq and mode == "SIMPLE":
            inner = seq[:-1] if len(seq) > 1 and seq[-1] == seq[0] else seq
            if len(set(inner)) != len(inner) or (seq[-1] in seq[1:-1]):
                errs.append("SIMPLE repeats a vertex")
        if "cost" in row and row["cost"] is not None and abs(float(row["cost"]) - cost) > 1e-9:
            errs.append(f"reported cost {row['cost']} != sum of edge costs {cost}")
        return errs


def has_infinite_walks(con, spec):
    """True if some walk src->dst can be pumped (a cycle lies on a src->dst route), i.e. unbounded ALL WALK is infinite."""
    import networkx as nx
    g = Graph(con, spec)
    G = nx.DiGraph()
    G.add_nodes_from(g.key_of)
    loops = set()
    for u, lst in g.adj.items():
        for _e, v, _c in lst:
            G.add_edge(u, v)
            if u == v:
                loops.add(u)
    fwd = set()
    for s in g.src:
        fwd |= nx.descendants(G, s) | {s}
    bwd = set()
    for d in g.dst:
        bwd |= nx.ancestors(G, d) | {d}
    mid = fwd & bwd
    if mid & loops:
        return True
    return any(len(c) > 1 and (c & mid) for c in nx.strongly_connected_components(G))


def _r(x):
    return round(float(x), 9) if isinstance(x, float) else x


def check(con, spec, cols, rows):
    """Compare SQLitePGQ rows (list of dicts) with the oracle. Returns (ok, detail)."""
    g = Graph(con, spec)
    sel = spec["sel"]
    k = spec.get("k", 1)
    if sel == "ANY":
        sel, k = "ANY k", 1
    problems = []
    # structural validation of every returned path
    for r in rows:
        for e in g.validate(r):
            problems.append(f"row {r}: {e}")
            break
    by_pair = defaultdict(list)
    for r in rows:
        by_pair[(r["a"], r["b"])].append(r)

    unbounded_walk = spec.get("mode", "WALK") == "WALK" and spec.get("max") is None
    if sel in ("CHEAPEST", "ANY CHEAPEST") and unbounded_walk:
        exp = {(g.key_of[s], g.key_of[d]): c for (s, d), (c, _, _) in g.cheapest().items()}
        got = {}
        for p, rs in by_pair.items():
            if len(rs) != 1:
                problems.append(f"pair {p}: {len(rs)} rows, expected 1")
            got[p] = rs[0].get("cost")
        for p in sorted(set(exp) | set(got), key=str):
            if p not in got:
                problems.append(f"missing pair {p} (cost {exp[p]})")
            elif p not in exp:
                problems.append(f"unexpected pair {p}")
            elif got[p] is not None and abs(float(got[p]) - exp[p]) > 1e-9:
                problems.append(f"pair {p}: cost {got[p]}, expected {exp[p]}")
        return not problems, "; ".join(problems[:6]), len(exp)
    if sel == "CHEAPEST":
        sel = "ANY CHEAPEST"

    if unbounded_walk and sel == "ALL CHEAPEST":
        mins = g.cheapest()
        paths = g.enumerate(10 ** 9, cost_bound=max((c for c, _, _ in mins.values()), default=0))
    elif unbounded_walk and sel == "CHEAPEST k":
        raise ValueError("oracle needs an upper bound for CHEAPEST k over walks")
    elif spec.get("mode", "WALK") == "WALK" and sel in ("ALL SHORTEST", "ANY SHORTEST", "PAIRS",
                                                        "SHORTEST k", "SHORTEST k GROUPS", "ANY k"):
        ml = g.min_lengths()
        hi = spec.get("max")
        c = max(ml.values(), default=0)
        if sel in ("ALL SHORTEST", "ANY SHORTEST", "PAIRS"):
            paths = g.enumerate(c if hi is None else min(c, hi))
        else:  # iterative deepening until every reachable pair has k paths / k length groups
            limit = c + g.nv + k + 1 if hi is None else hi
            while True:
                paths = g.enumerate(min(c, limit))
                per = defaultdict(list)
                for vs, es, _ in paths:
                    per[(vs[0], vs[-1])].append(len(es))
                need = (lambda L: len(set(L)) >= k) if sel == "SHORTEST k GROUPS" else (lambda L: len(L) >= k)
                if c >= limit or all(need(per.get(pq, [])) for pq in ml):
                    break
                c += 1
            if sel == "SHORTEST k GROUPS":
                pass
    else:
        paths = g.enumerate(g.cap())
    allp = defaultdict(list)
    for vs, es, c in paths:
        allp[(g.key_of[vs[0]], g.key_of[vs[-1]])].append((vs, es, c))
    want_cols = [c for c in ("a", "b", "len", "cost", "v", "e") if c in cols]

    def as_row(p, path):
        vs, es, c = path
        d = {"a": p[0], "b": p[1], "len": len(es), "cost": _r(c), "v": tuple(vs), "e": tuple(es)}
        return tuple(d[c] for c in want_cols)

    def got_row(r):
        out = []
        for c in want_cols:
            x = r.get(c)
            if c in ("v", "e") and x is not None:
                x = tuple(json.loads(x) if isinstance(x, str) else x)
            out.append(_r(x))
        return tuple(out)

    expected_n = 0
    for p in sorted(set(allp) | set(by_pair), key=str):
        ps, rs = allp.get(p, []), by_pair.get(p, [])
        lens = sorted(len(x[1]) for x in ps)
        if sel in ("ALL", "ALL SHORTEST", "SHORTEST k GROUPS", "ALL CHEAPEST"):
            if sel == "ALL SHORTEST" and ps:
                m = lens[0]
                ps = [x for x in ps if len(x[1]) == m]
            if sel == "SHORTEST k GROUPS" and ps:
                keep = sorted(set(lens))[:k]
                ps = [x for x in ps if len(x[1]) in keep]
            if sel == "ALL CHEAPEST" and ps:
                m = min(x[2] for x in ps)
                ps = [x for x in ps if abs(x[2] - m) <= 1e-9]
            exp = sorted((as_row(p, x) for x in ps), key=str)
            got = sorted((got_row(r) for r in rs), key=str)
            expected_n += len(exp)
            if exp != got:
                miss = [x for x in exp if x not in got]
                extra = [x for x in got if x not in exp]
                problems.append(f"pair {p}: expected {len(exp)} rows got {len(got)}; missing {miss[:3]} extra {extra[:3]}")
        elif sel in ("ANY SHORTEST", "PAIRS"):
            expected_n += 1 if ps else 0
            if not ps and rs:
                problems.append(f"pair {p}: unexpected {len(rs)} rows")
            elif ps and len(rs) != 1:
                problems.append(f"pair {p}: {len(rs)} rows, expected 1")
            elif ps and "len" in rs[0] and rs[0]["len"] != lens[0]:
                problems.append(f"pair {p}: len {rs[0]['len']}, expected {lens[0]}")
        elif sel == "ANY CHEAPEST":
            expected_n += 1 if ps else 0
            if not ps and rs:
                problems.append(f"pair {p}: unexpected {len(rs)} rows")
            elif ps and len(rs) != 1:
                problems.append(f"pair {p}: {len(rs)} rows, expected 1")
            elif ps and abs(float(rs[0].get("cost")) - min(x[2] for x in ps)) > 1e-9:
                problems.append(f"pair {p}: cost {rs[0].get('cost')}, expected {min(x[2] for x in ps)}")
        elif sel == "CHEAPEST k":
            exp = [_r(x) for x in sorted(x[2] for x in ps)[:k]]
            expected_n += len(exp)
            got = sorted(_r(float(r.get("cost"))) for r in rs)
            if got != exp:
                problems.append(f"pair {p}: costs {got}, expected {exp}")
        elif sel == "SHORTEST k":
            exp = lens[:k]
            expected_n += len(exp)
            got = sorted(r.get("len") for r in rs)
            if got != exp:
                problems.append(f"pair {p}: lengths {got}, expected {exp}")
        elif sel == "ANY k":
            n = min(k, len(ps))
            expected_n += n
            if len(rs) != n:
                problems.append(f"pair {p}: {len(rs)} rows, expected {n}")
        else:
            raise ValueError(sel)
        if sel in ("SHORTEST k", "ANY k", "CHEAPEST k") and rs and "e" in rs[0]:
            ids = [got_row(r) for r in rs]
            if len(set(ids)) != len(ids):
                problems.append(f"pair {p}: duplicate paths returned")
    return not problems, "; ".join(problems[:6]), expected_n

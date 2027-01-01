#!/usr/bin/env python3
"""Self-test: cross-check tests/pathoracle.py against networkx on the corpus graphs."""
import sqlite3
import sys
from pathlib import Path

import networkx as nx

sys.path.insert(0, str(Path(__file__).resolve().parent))
import difftest as t  # noqa: E402
import pathoracle as po  # noqa: E402

con = sqlite3.connect(":memory:")
for g, (schema, _) in t.DATASETS.items():
    con.executescript((t.CORPUS / schema).read_text())
fails = 0


def chk(name, cond, info=""):
    global fails
    if not cond:
        fails += 1
        print("FAIL", name, info)


# cheapest (unbounded walk, min 1) vs Dijkstra on wgraph (MultiDiGraph -> keep min parallel weight)
W = dict(v="City", key="id", e="Road", es="src", ed="dst", dir="out", min=1, max=None, mode="WALK", cost="w")
G = nx.DiGraph()
for s, d, w in con.execute("SELECT src, dst, w FROM Road"):
    if not G.has_edge(s, d) or G[s][d]["weight"] > w:
        G.add_edge(s, d, weight=w)
for src in range(1, 14):
    g = po.Graph(con, dict(W, src=f"id = {src}", sel="ANY CHEAPEST"))
    got = {g.key_of[d]: c for (s, d), (c, _, _) in g.cheapest().items()}
    if src in G:
        dist = nx.single_source_dijkstra_path_length(G, src)
        ref = {k: v for k, v in dist.items() if k != src}
        cands = [dist[p] + G[p][src]["weight"] for p in G.predecessors(src) if p in dist]
        if cands:
            ref[src] = min(cands)
    else:
        ref = {}
    chk(f"cheapest from {src}", {k: round(v, 9) for k, v in got.items()} == {k: round(v, 9) for k, v in ref.items()}, (got, ref))

# all shortest path counts vs networkx on snb (simple digraph), excluding s == t
S = dict(v="Person", key="id", e="Person_knows_person", es="person1id", ed="person2id", dir="out", min=1, max=None,
         mode="WALK", sel="ALL SHORTEST")
H = nx.DiGraph(list(con.execute("SELECT person1id, person2id FROM Person_knows_person")))
for src in H.nodes:
    g = po.Graph(con, dict(S, src=f"id = {src}"))
    ml = g.min_lengths()
    paths = g.enumerate(max(ml.values(), default=0))
    cnt = {}
    for vs, es, _ in paths:
        p = g.key_of[vs[-1]]
        if len(es) == ml[(vs[0], vs[-1])]:
            cnt[p] = cnt.get(p, 0) + 1
    cnt.pop(src, None)
    ref = {d: len(list(nx.all_shortest_paths(H, src, d))) for d in nx.descendants(H, src)}
    chk(f"all shortest from {src}", cnt == ref, (cnt, ref))

# ACYCLIC all paths vs nx.all_simple_paths on snb
for src in H.nodes:
    g = po.Graph(con, dict(S, src=f"id = {src}", mode="ACYCLIC", sel="ALL"))
    mine = sorted(tuple(g.key_of[v] for v in vs) for vs, es, _ in g.enumerate(g.cap()))
    ref = sorted(tuple(p) for d in H.nodes if d != src for p in nx.all_simple_paths(H, src, d))
    chk(f"acyclic from {src}", mine == ref, (len(mine), len(ref)))

print("oracle self-test:", "OK" if not fails else f"{fails} failures")
sys.exit(1 if fails else 0)

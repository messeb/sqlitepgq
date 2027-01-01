#!/usr/bin/env python3
"""Generate the M0 benchmark graph: person(id, name), knows(src, dst).

Default: 100k persons, 1M distinct directed edges (avg out-degree 10), no
self-loops. Half of the destinations are uniform, half are skewed towards
low ids (popular people), giving a heavy-tailed in-degree like a social graph.
Deterministic for a given --seed.

usage: python3 bench/gen_data.py [--persons N] [--edges M] [--seed S] [--out PATH]
"""
import argparse, os, random, sqlite3, time

ap = argparse.ArgumentParser()
ap.add_argument("--persons", type=int, default=100_000)
ap.add_argument("--edges", type=int, default=1_000_000)
ap.add_argument("--seed", type=int, default=42)
ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "data", "social.db"))
a = ap.parse_args()

t0 = time.time()
rnd = random.Random(a.seed)
n = a.persons
edges = set()
while len(edges) < a.edges:
    s = rnd.randrange(n) + 1
    if rnd.random() < 0.5:
        d = rnd.randrange(n) + 1
    else:
        d = int(n * rnd.random() ** 3) + 1  # skewed to low ids
    if s != d:
        edges.add((s, d))
edges = sorted(edges)

os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
if os.path.exists(a.out):
    os.remove(a.out)
db = sqlite3.connect(a.out)
db.executescript("""
PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;
CREATE TABLE person(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE knows(src INTEGER NOT NULL REFERENCES person(id),
                   dst INTEGER NOT NULL REFERENCES person(id));
""")
first = ["Alice", "Bob", "Carol", "Dave", "Eve", "Frank", "Grace", "Heidi", "Ivan", "Judy"]
db.executemany("INSERT INTO person VALUES (?, ?)",
               ((i, f"{first[i % 10]}{i}") for i in range(1, n + 1)))
db.executemany("INSERT INTO knows VALUES (?, ?)", edges)
db.executescript("""
CREATE INDEX knows_src_dst ON knows(src, dst);
CREATE INDEX knows_dst_src ON knows(dst, src);
ANALYZE;
""")
db.commit()
db.close()
print(f"wrote {a.out}: {n} persons, {len(edges)} edges in {time.time()-t0:.1f}s")

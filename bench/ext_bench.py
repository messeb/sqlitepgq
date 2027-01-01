#!/usr/bin/env python3
"""M6 Part 2: CTE vs CSR engine through the sqlitepgq extension.

Uses a copy of bench/data/social.db (the graph catalog gets written into it),
the same start/target vertices as bench/baseline.json, and graph_table_json(..., engine).
modes: json = end to end via graph_table_json; sql = the engine's generated SQL
(pgq_to_sql) with count(*), i.e. without JSON row encoding.
cold = fresh connection, first query (for csr this includes loading + building the CSR);
warm = median of --reps further runs on the same connection.
usage: python3 bench/ext_bench.py [--ext target/release/libsqlitepgq] [--reps 3]
"""
import argparse, json, os, shutil, sqlite3, statistics, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
ap = argparse.ArgumentParser()
ap.add_argument("--db", default=os.path.join(HERE, "data", "social.db"))
ap.add_argument("--ext", default=os.path.join(ROOT, "target", "release", "libsqlitepgq"))
ap.add_argument("--reps", type=int, default=3)
ap.add_argument("--timeout", type=float, default=30.0)
a = ap.parse_args()

meta = json.load(open(os.path.join(HERE, "baseline.json")))["meta"]
starts, targets = meta["starts"], meta["targets"]
db = os.path.join(tempfile.mkdtemp(), "social_ext.db")
shutil.copy(a.db, db)

def connect():
    c = sqlite3.connect(db)
    c.enable_load_extension(True)
    c.load_extension(a.ext)
    c.execute("PRAGMA hard_heap_limit = 1073741824")  # 1 GiB: keep CTE runs bounded
    c.execute("PRAGMA temp_store = FILE")
    return c

import fcntl
_lock = open("/tmp/pgq-heavy.lock", "w")
fcntl.flock(_lock, fcntl.LOCK_EX)  # one heavy job at a time on this machine
c = connect()
c.execute("""SELECT pgq_create_graph('CREATE PROPERTY GRAPH social
  VERTEX TABLES (person LABEL Person)
  EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                     DESTINATION KEY (dst) REFERENCES person (id) LABEL Knows)')""")
c.commit(); c.close()

REACH = "MATCH p = (a:Person WHERE a.id = {s})-[k:Knows]->{{1,{k}}}(b:Person) COLUMNS (b.id AS id, path_length(p) AS len)"
SP = "MATCH p = ANY SHORTEST (a:Person WHERE a.id = {s})-[k:Knows]->{{1,{k}}}(b:Person WHERE b.id = {t}) COLUMNS (path_length(p) AS len, vertices(p) AS v)"
SP_UNB = "MATCH p = ANY SHORTEST (a:Person WHERE a.id = {s})-[k:Knows]->+(b:Person WHERE b.id = {t}) COLUMNS (path_length(p) AS len)"
SQL = "SELECT count(*), max(value ->> '$.len') FROM graph_table_json('social', ?, ?)"

class Timeout(Exception): pass

def timed(conn, q, engine, mode):
    deadline = time.perf_counter() + a.timeout
    conn.set_progress_handler(lambda: 1 if time.perf_counter() > deadline else 0, 10000)
    t = time.perf_counter()
    try:
        if mode == "json":
            r = conn.execute(SQL, (q, engine)).fetchone()
        else:  # "sql": run the engine's generated SQL directly, count rows (no JSON)
            gen = conn.execute("SELECT pgq_to_sql('social', ?, ?)", (q, engine)).fetchone()[0]
            r = conn.execute(f"SELECT count(*), max(len) FROM ({gen})").fetchone()
    except sqlite3.OperationalError as e:
        if "interrupt" in str(e): raise Timeout()
        raise
    finally:
        conn.set_progress_handler(None, 0)
    return (time.perf_counter() - t) * 1000, tuple(r)

def measure(template, k, engine, mode):
    cold, warm, vals = [], [], []
    for s, t in zip(starts, targets):
        q = template.format(s=s, t=t, k=k)
        conn = connect()
        try:
            ms, r = timed(conn, q, engine, mode); cold.append(ms); vals.append(r)
            w = [timed(conn, q, engine, mode)[0] for _ in range(a.reps)]
            warm.append(statistics.median(w))
        finally:
            conn.close()
    return statistics.median(cold), statistics.median(warm), vals

rows = []
def bench(label, template, k, mode):
    res = {}
    for engine in ("cte", "csr"):
        try:
            res[engine] = measure(template, k, engine, mode)
        except Timeout:
            res[engine] = None
    if res["cte"] and res["csr"]:
        assert [v[0] for v in res["cte"][2]] == [v[0] for v in res["csr"][2]], (label, k, res)
    rows.append((label, mode, k, res))
    f = lambda r: "timeout" if r is None else f"cold {r[0]:.1f} / warm {r[1]:.2f} ms"
    print(f"{label} {mode} k={k}: cte {f(res['cte'])} | csr {f(res['csr'])} | vals {(res['csr'] or res['cte'])[2]}", flush=True)

for mode in ("json", "sql"):
    for k in range(1, 7):
        bench("reach", REACH, k, mode)
    for k in (4, 6):
        bench("any_shortest", SP, k, mode)
    bench("any_shortest_unbounded", SP_UNB, "+", mode)
json.dump(rows, open(os.path.join(HERE, "ext_results.json"), "w"), indent=1)

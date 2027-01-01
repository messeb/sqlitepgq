#!/usr/bin/env python3
"""Phase 2 extension benchmarks: path selectors, modes, cheapest paths, plan cache, streaming.

Uses a copy of bench/data/social.db with an extra deterministic edge weight
knows.w in 1..10, the start/target vertices from bench/baseline.json and
graph_table_json(..., engine). cold = first query on a fresh connection
(csr: includes CSR load + build), warm = median of --reps further runs.
usage: python3 bench/ext_bench2.py [--ext target/release/libsqlitepgq] [--reps 3] [--timeout 20]
writes bench/ext_results2.json
"""
import argparse, json, os, resource, shutil, sqlite3, statistics, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
ap = argparse.ArgumentParser()
ap.add_argument("--db", default=os.path.join(HERE, "data", "social.db"))
ap.add_argument("--ext", default=os.path.join(ROOT, "target", "release", "libsqlitepgq"))
ap.add_argument("--reps", type=int, default=3)
ap.add_argument("--timeout", type=float, default=20.0)
ap.add_argument("--only", default="", help="comma-separated section names: paths,cache,stream")
ap.add_argument("--heap-mb", type=int, default=1024, help="SQLite hard_heap_limit per connection")
ap.add_argument("--max-paths", type=int, default=1_000_000, help="pgq_config max_paths")
ap.add_argument("--case", type=int, default=-1, help=argparse.SUPPRESS)  # internal: run one PATHS case
ap.add_argument("--engine", default="", help=argparse.SUPPRESS)
ap.add_argument("--dbpath", default="", help=argparse.SUPPRESS)
a = ap.parse_args()
only = set(filter(None, a.only.split(",")))

meta = json.load(open(os.path.join(HERE, "baseline.json")))["meta"]
starts, targets = meta["starts"], meta["targets"]
db = a.dbpath or os.path.join(tempfile.mkdtemp(), "social_ext2.db")


def connect(max_paths=None):
    c = sqlite3.connect(db)
    c.enable_load_extension(True)
    c.load_extension(a.ext)
    # bound memory: SQLite heap (CTE intermediate rows) and spill temp b-trees to disk
    c.execute(f"PRAGMA hard_heap_limit = {a.heap_mb * 1024 * 1024}")
    c.execute("PRAGMA temp_store = FILE")
    c.execute("PRAGMA cache_size = -65536")
    c.execute("SELECT pgq_config('max_paths', ?)", (max_paths or a.max_paths,))
    return c


def setup():
    shutil.copy(a.db, db)
    c = connect()
    c.execute("ALTER TABLE knows ADD COLUMN w INTEGER")
    c.execute("UPDATE knows SET w = ((src * 7919 + dst * 104729) % 10) + 1")
    c.execute("""SELECT pgq_create_graph('CREATE PROPERTY GRAPH social
      VERTEX TABLES (person LABEL Person)
      EDGE TABLES (knows SOURCE KEY (src) REFERENCES person (id)
                         DESTINATION KEY (dst) REFERENCES person (id) LABEL Knows COST w)')""")
    c.commit()
    c.close()


A = "(a:Person WHERE a.id = {s})"
B = "(b:Person WHERE b.id = {t})"
COLS = "COLUMNS (b.id AS id, path_length(p) AS len, path_cost(p) AS c)"
# name, query template (s = start, t = target)
PATHS = [
    ("ANY SHORTEST a->b {1,6}", f"MATCH p = ANY SHORTEST {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ALL SHORTEST a->b {1,6}", f"MATCH p = ALL SHORTEST {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ALL SHORTEST a->b +", f"MATCH p = ALL SHORTEST {A}-[k:Knows]->+{B} {COLS}"),
    ("SHORTEST 3 a->b {1,6}", f"MATCH p = SHORTEST 3 {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("SHORTEST 2 GROUPS a->b {1,6}", f"MATCH p = SHORTEST 2 GROUPS {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ANY CHEAPEST a->b {1,6}", f"MATCH p = ANY CHEAPEST {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ANY CHEAPEST a->b +", f"MATCH p = ANY CHEAPEST {A}-[k:Knows]->+{B} {COLS}"),
    ("ALL CHEAPEST a->b {1,6}", f"MATCH p = ALL CHEAPEST {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("CHEAPEST 3 a->b +", f"MATCH p = CHEAPEST 3 {A}-[k:Knows]->+{B} {COLS}"),
    ("ANY SHORTEST TRAIL a->b {1,6}", f"MATCH p = ANY SHORTEST TRAIL {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ALL SHORTEST ACYCLIC a->b {1,6}", f"MATCH p = ALL SHORTEST ACYCLIC {A}-[k:Knows]->{{{{1,6}}}}{B} {COLS}"),
    ("ALL ACYCLIC a->b {1,5}", f"MATCH p = ALL ACYCLIC {A}-[k:Knows]->{{{{1,5}}}}{B} {COLS}"),
    ("ALL TRAIL from a {1,3}", f"MATCH p = ALL TRAIL {A}-[k:Knows]->{{{{1,3}}}}(b:Person) {COLS}"),
    ("ALL SIMPLE from a {1,4}", f"MATCH p = ALL SIMPLE {A}-[k:Knows]->{{{{1,4}}}}(b:Person) {COLS}"),
    ("ALL SHORTEST from a {1,3}", f"MATCH p = ALL SHORTEST {A}-[k:Knows]->{{{{1,3}}}}(b:Person) {COLS}"),
]
SQL = ("SELECT count(*), min(CAST(value ->> '$.c' AS REAL)), sum(CAST(value ->> '$.len' AS INTEGER)) "
       "FROM graph_table_json('social', ?, ?)")


class Timeout(Exception):
    pass


def guard(conn):
    deadline = time.perf_counter() + a.timeout
    conn.set_progress_handler(lambda: 1 if time.perf_counter() > deadline else 0, 10000)


def run(conn, sql, params):
    guard(conn)
    t = time.perf_counter()
    try:
        r = conn.execute(sql, params).fetchall()
    except (sqlite3.OperationalError, MemoryError) as e:
        if "interrupt" in str(e):
            raise Timeout()
        raise
    finally:
        conn.set_progress_handler(None, 0)
    return (time.perf_counter() - t) * 1000, r


def measure(template, engine):
    cold, warm, vals = [], [], []
    for s, t in zip(starts, targets):
        q = template.format(s=s, t=t)
        conn = connect()
        try:
            ms, r = run(conn, SQL, (q, engine))
            cold.append(ms)
            vals.append(tuple(r[0]))
            warm.append(statistics.median(run(conn, SQL, (q, engine))[0] for _ in range(a.reps)))
        finally:
            conn.close()
    return statistics.median(cold), statistics.median(warm), vals



OUT = os.path.join(HERE, "ext_results2.json")
out = {"paths": [], "cache": [], "stream": []}
if only and os.path.exists(OUT):  # partial run: keep the other sections
    out.update({k: v for k, v in json.load(open(OUT)).items() if k not in only})


def peak_mb():
    r = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return r / (1024 * 1024) if sys.platform == "darwin" else r / 1024


if a.case >= 0:
    # child: one (case, engine), result as JSON on stdout
    try:
        r = measure(PATHS[a.case][1], a.engine)
    except Timeout:
        r = None
    except sqlite3.Error as e:
        r = ["error", str(e)[:200]]
    print(json.dumps({"res": r, "peak_mb": peak_mb()}))
    sys.exit(0)

# one heavy job at a time on this machine (shared with the other agents' test runs)
import fcntl
_lock = open("/tmp/pgq-heavy.lock", "w")
print("waiting for /tmp/pgq-heavy.lock ...", flush=True)
fcntl.flock(_lock, fcntl.LOCK_EX)
setup()


def child(i, engine):
    """Run one case in a fresh process so memory is returned after each case."""
    cmd = [sys.executable, os.path.abspath(__file__), "--case", str(i), "--engine", engine, "--dbpath", db,
           "--ext", a.ext, "--reps", str(a.reps), "--timeout", str(a.timeout),
           "--heap-mb", str(a.heap_mb), "--max-paths", str(a.max_paths)]
    p = subprocess.run(cmd, capture_output=True, text=True)
    try:
        return json.loads(p.stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        return {"res": ["error", (p.stderr or "crashed").strip().splitlines()[-1][:200]], "peak_mb": None}


def show(r):
    if r is None:
        return "timeout"
    if r[0] == "error":
        return f"error: {r[1]}"
    return f"cold {r[0]:.1f} / warm {r[1]:.2f} ms"


if not only or "paths" in only:
    for i, (name, tpl) in enumerate(PATHS):
        res, peak = {}, {}
        for engine in ("cte", "csr"):
            c = child(i, engine)
            res[engine], peak[engine] = c["res"], c["peak_mb"]
        ok = [r for r in res.values() if r and r[0] != "error"]
        agree = res["cte"][2] == res["csr"][2] if len(ok) == 2 else None
        out["paths"].append({"name": name, "cte": res["cte"], "csr": res["csr"], "agree": agree, "peak_mb": peak})
        vals = res["csr"][2] if res["csr"] and res["csr"][0] != "error" else None
        print(f"{name}: cte {show(res['cte'])} | csr {show(res['csr'])} | agree {agree} | "
              f"peak MB {peak} | csr vals {vals}", flush=True)
        json.dump(out, open(OUT, "w"), indent=1)

if not only or "cache" in only:
    # plan cache + CSR cache, csr engine. Plans are keyed by query text.
    QS = {
        "reach {1,4} (json)": "MATCH p = (a:Person WHERE a.id = {s})-[k:Knows]->{{1,4}}(b:Person) COLUMNS (b.id AS id, path_length(p) AS len)",
        "1-hop join": "MATCH (a:Person WHERE a.id = {s})-[k:Knows]->(b:Person) COLUMNS (b.id AS id)",
        "ANY CHEAPEST a->b +": f"MATCH p = ANY CHEAPEST {A}-[k:Knows]->+{B} {COLS}",
    }
    S = "SELECT count(*) FROM graph_table_json('social', ?, 'csr')"
    for name, tpl in QS.items():
        qs = [tpl.format(s=s, t=t) for s, t in zip(starts, targets)]
        conn = connect()
        cold = run(conn, S, (qs[0],))[0]  # plan miss + CSR build
        miss = statistics.median(run(conn, S, (q,))[0] for q in qs[1:])  # new text: plan miss, CSR hit
        hit = statistics.median(run(conn, S, (q,))[0] for q in qs for _ in range(a.reps))  # plan hit + CSR hit
        run(conn, "SELECT pgq_cache_clear()", ())
        cleared = run(conn, S, (qs[0],))[0]  # both rebuilt
        to_sql = statistics.median(run(conn, "SELECT pgq_to_sql('social', ?, 'csr')", (q,))[0] for q in qs)
        stats = json.loads(conn.execute("SELECT pgq_cache_stats()").fetchone()[0])
        conn.close()
        row = dict(name=name, cold=cold, plan_hit=hit, plan_miss_csr_hit=miss, after_clear=cleared,
                   pgq_to_sql=to_sql, stats=stats)
        out["cache"].append(row)
        print(f"cache {name}: cold {cold:.1f} | plan+csr hit {hit:.3f} | plan miss, csr hit {miss:.3f} | "
              f"after clear {cleared:.1f} | pgq_to_sql {to_sql:.3f} ms | {stats}", flush=True)

if not only or "stream" in only:
    QS = {
        "reach {1,6}": "MATCH p = (a:Person WHERE a.id = {s})-[k:Knows]->{{1,6}}(b:Person) COLUMNS (b.id AS id, path_length(p) AS len)",
        "fixed 3-hop join": "MATCH (a:Person WHERE a.id = {s})-[:Knows]->(x:Person)-[:Knows]->(y:Person)-[:Knows]->(b:Person) COLUMNS (b.id AS id)",
        "ALL SIMPLE {1,4}": f"MATCH p = ALL SIMPLE {A}-[k:Knows]->{{{{1,4}}}}(b:Person) {COLS}",
    }
    for name, tpl in QS.items():
        for engine in ("cte", "csr"):
            full, lim, first = [], [], []
            try:
                for s in starts:
                    q = tpl.format(s=s, t=0)
                    conn = connect()
                    run(conn, "SELECT count(*) FROM graph_table_json('social', ?, ?)", (q, engine))  # warm caches
                    full.append(statistics.median(run(conn, "SELECT value FROM graph_table_json('social', ?, ?)", (q, engine))[0] for _ in range(a.reps)))
                    lim.append(statistics.median(run(conn, "SELECT value FROM graph_table_json('social', ?, ?) LIMIT 10", (q, engine))[0] for _ in range(a.reps)))
                    ts = []
                    for _ in range(a.reps):
                        guard(conn)
                        t = time.perf_counter()
                        cur = conn.execute("SELECT value FROM graph_table_json('social', ?, ?)", (q, engine))
                        cur.fetchone()
                        ts.append((time.perf_counter() - t) * 1000)
                        cur.close()
                        conn.set_progress_handler(None, 0)
                    first.append(statistics.median(ts))
                    conn.close()
                row = dict(name=name, engine=engine, full=statistics.median(full),
                           limit10=statistics.median(lim), first_row=statistics.median(first))
            except (Timeout, sqlite3.OperationalError):
                row = dict(name=name, engine=engine, full=None, limit10=None, first_row=None)
            out["stream"].append(row)
            print(f"stream {name} {engine}: {row}", flush=True)

json.dump(out, open(OUT, "w"), indent=1)

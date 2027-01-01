#!/usr/bin/env python3
"""Phase-2 robustness: plan cache invalidation, streaming / early stop, per-connection engine isolation.

Each check runs in its own child process (a crash is reported as CRASH, a hang as TIMEOUT).
Status: PASS, FAIL, PENDING (an API the check needs, e.g. pgq_cache_stats(), does not exist yet), CRASH, TIMEOUT.
Appends a section to tests/REPORT.md.

Usage: tests/.venv/bin/python tests/robustness2.py [-v] [--only NAME]
"""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import difftest as t  # noqa: E402

EXT = t.find_ext(None)


class Pending(Exception):
    pass


def connect(path=":memory:", engine=None):
    con = sqlite3.connect(path, check_same_thread=False, isolation_level=None)
    con.enable_load_extension(True)
    con.load_extension(EXT)
    if engine:
        con.execute("SELECT pgq_engine(?)", (engine,)).fetchall()
    return con


def need(con, sql):
    try:
        return con.execute(sql).fetchall()
    except sqlite3.OperationalError as e:
        if "no such function" in str(e) or "wrong number of arguments" in str(e):
            raise Pending(f"{sql}: {e}")
        raise


def gt(con, graph, q, engine=None):
    if engine:
        cur = con.execute("SELECT value FROM graph_table_json(?, ?, ?)", (graph, q, engine))
    else:
        cur = con.execute("SELECT value FROM graph_table_json(?, ?)", (graph, q))
    return [json.loads(r[0]) for r in cur.fetchall()]


SMALL = """
CREATE TABLE p (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE e1 (s INTEGER, d INTEGER, w REAL);
CREATE TABLE e2 (s INTEGER, d INTEGER, w REAL);
INSERT INTO p VALUES (1,'a'),(2,'b'),(3,'c'),(4,'d');
INSERT INTO e1 VALUES (1,2,1),(2,3,1),(3,4,1);
INSERT INTO e2 VALUES (1,4,1),(4,3,1);
"""


def ddl(edge="e1", label="K", extra=""):
    return (f"CREATE OR REPLACE PROPERTY GRAPH g VERTEX TABLES (p LABEL P) EDGE TABLES ({edge} SOURCE KEY (s) "
            f"REFERENCES p (id) DESTINATION KEY (d) REFERENCES p (id) LABEL {label}{extra})")


FIX = "MATCH (a:P WHERE a.id = 1)-[k:K]->(b:P) COLUMNS (b.id AS b)"
QUANT = "MATCH p = ANY SHORTEST (a:P WHERE a.id = 1)-[k:K]->+(b:P) COLUMNS (b.id AS b, path_length(p) AS len)"


def small_db(path=":memory:", engine=None):
    con = connect(path, engine)
    con.executescript(SMALL)
    con.execute("SELECT pgq_create_graph(?)", (ddl(),)).fetchall()
    return con


def bset(rows, key="b"):
    return sorted(r[key] for r in rows)


# ------------------------------------------------------------------ plan cache
def cache_hits_counted():
    con = small_db()
    need(con, "SELECT pgq_cache_clear()")
    s0 = json.loads(need(con, "SELECT pgq_cache_stats()")[0][0])
    for _ in range(5):
        gt(con, "g", FIX)
    s1 = json.loads(con.execute("SELECT pgq_cache_stats()").fetchone()[0])
    assert s1["hits"] - s0["hits"] >= 4, (s0, s1)
    assert s1["misses"] - s0["misses"] >= 1, (s0, s1)
    return f"{s0} -> {s1}"


def cache_replace_graph_other_edge_table():
    con = small_db()
    for q in (FIX, QUANT):
        before = gt(con, "g", q)
        con.execute("SELECT pgq_create_graph(?)", (ddl("e2"),)).fetchall()
        after = gt(con, "g", q)
        con.execute("SELECT pgq_create_graph(?)", (ddl("e1"),)).fetchall()
        again = gt(con, "g", q)
        assert bset(before) != bset(after), f"stale plan after CREATE OR REPLACE: {before} == {after}"
        assert bset(before) == bset(again), (before, again)
    return "plans follow CREATE OR REPLACE"


def cache_replace_graph_label_change():
    con = small_db()
    gt(con, "g", FIX)
    con.execute("SELECT pgq_create_graph(?)", (ddl(label="Other"),)).fetchall()
    try:
        rows = gt(con, "g", FIX)
    except sqlite3.Error as e:
        return f"error as expected: {e}"
    raise AssertionError(f"label K no longer exists but query returned {rows}")


def cache_drop_graph():
    con = small_db()
    gt(con, "g", QUANT)
    con.execute("SELECT pgq_drop_graph('g')").fetchall()
    try:
        rows = gt(con, "g", QUANT)
    except sqlite3.Error as e:
        return f"error as expected: {e}"
    raise AssertionError(f"dropped graph still answered from cache: {rows}")


def cache_alter_add_column():
    con = small_db()
    gt(con, "g", FIX)
    con.execute("ALTER TABLE p ADD COLUMN age INTEGER DEFAULT 7")
    con.execute("SELECT pgq_create_graph(?)", (ddl(),)).fetchall()
    rows = gt(con, "g", "MATCH (a:P WHERE a.id = 1)-[k:K]->(b:P) COLUMNS (b.id AS b, b.age AS age)")
    assert rows == [{"b": 2, "age": 7}], rows
    return str(rows)


def cache_alter_add_column_no_redefine():
    """Graph defined before ADD COLUMN; DuckPGQ exposes all columns, so the new one should be visible or error."""
    con = small_db()
    gt(con, "g", FIX)
    con.execute("ALTER TABLE p ADD COLUMN age INTEGER DEFAULT 7")
    try:
        rows = gt(con, "g", "MATCH (a:P WHERE a.id = 1)-[k:K]->(b:P) COLUMNS (b.id AS b, b.age AS age)")
    except sqlite3.Error as e:
        return f"error (acceptable): {e}"
    assert rows == [{"b": 2, "age": 7}], rows
    return str(rows)


def cache_rename_column():
    con = small_db()
    q = "MATCH (a:P WHERE a.id = 1)-[k:K]->(b:P) COLUMNS (b.name AS n)"
    gt(con, "g", q)
    con.execute("ALTER TABLE p RENAME COLUMN name TO title")
    try:
        rows = gt(con, "g", q)
    except sqlite3.Error as e:
        return f"error as expected: {e}"
    raise AssertionError(f"renamed column still answered: {rows}")


def cache_drop_base_table():
    con = small_db()
    gt(con, "g", QUANT)
    con.execute("DROP TABLE e1")
    for q in (FIX, QUANT):
        try:
            rows = gt(con, "g", q)
            raise AssertionError(f"dropped base table but got {rows}")
        except sqlite3.Error:
            pass
    return "both queries error"


def cache_recreate_base_table_different_data():
    con = small_db()
    a = gt(con, "g", QUANT)
    con.executescript("DROP TABLE e1; CREATE TABLE e1 (s INTEGER, d INTEGER, w REAL); INSERT INTO e1 VALUES (1,3,1);")
    b = gt(con, "g", QUANT)
    assert bset(b) == [3], (a, b)
    return f"{bset(a)} -> {bset(b)}"


def cache_data_change_same_conn(engine):
    con = small_db(engine=engine)
    a = gt(con, "g", QUANT)
    con.execute("INSERT INTO e1 VALUES (4, 1, 1)")
    b = gt(con, "g", QUANT)
    con.execute("DELETE FROM e1 WHERE s = 2")
    c = gt(con, "g", QUANT)
    assert bset(a) == [2, 3, 4] and bset(b) == [1, 2, 3, 4] and bset(c) == [2], (a, b, c)
    return f"{bset(a)} -> {bset(b)} -> {bset(c)}"


def cache_data_change_other_conn(engine):
    d = tempfile.mkdtemp()
    path = os.path.join(d, "g.db")
    c1 = small_db(path, engine=engine)
    c2 = connect(path)
    a = gt(c1, "g", QUANT)
    c2.execute("INSERT INTO e1 VALUES (4, 1, 1)")
    b = gt(c1, "g", QUANT)
    c2.execute("UPDATE e1 SET d = 4 WHERE s = 1")
    c = gt(c1, "g", QUANT)
    assert bset(a) == [2, 3, 4] and bset(b) == [1, 2, 3, 4] and bset(c) == [1, 4], (a, b, c)
    # DDL through the other connection
    c2.execute("SELECT pgq_create_graph(?)", (ddl("e2"),)).fetchall()
    e = gt(c1, "g", QUANT)
    assert bset(e) == [3, 4], f"stale plan after DDL on other connection: {e}"
    return f"{bset(a)} -> {bset(b)} -> {bset(c)} -> (other DDL) {bset(e)}"


def cache_data_change_in_transaction(engine):
    con = small_db(engine=engine)
    gt(con, "g", QUANT)
    con.execute("BEGIN")
    con.execute("INSERT INTO e1 VALUES (4, 1, 1)")
    b = gt(con, "g", QUANT)
    con.execute("ROLLBACK")
    c = gt(con, "g", QUANT)
    assert bset(b) == [1, 2, 3, 4] and bset(c) == [2, 3, 4], (b, c)
    return f"in txn {bset(b)}, after rollback {bset(c)}"


def cache_clear_then_correct():
    con = small_db()
    gt(con, "g", QUANT)
    need(con, "SELECT pgq_cache_clear()")
    s = json.loads(con.execute("SELECT pgq_cache_stats()").fetchone()[0])
    assert s.get("plans", 0) == 0, s
    assert bset(gt(con, "g", QUANT)) == [2, 3, 4]
    return str(s)


def cache_same_name_two_databases():
    d = tempfile.mkdtemp()
    c1, c2 = small_db(os.path.join(d, "a.db")), connect(os.path.join(d, "b.db"))
    c2.executescript(SMALL.replace("(1,2,1),(2,3,1),(3,4,1)", "(1,4,1)"))
    c2.execute("SELECT pgq_create_graph(?)", (ddl(),)).fetchall()
    a, b = gt(c1, "g", QUANT), gt(c2, "g", QUANT)
    a2 = gt(c1, "g", QUANT)
    assert bset(a) == [2, 3, 4] and bset(b) == [4] and a == a2, (a, b)
    return "separate caches per database"


# ------------------------------------------------------------------ streaming
BIG_N = 3000


def big_db(engine=None):
    con = connect(engine=engine)
    con.executescript("""
      CREATE TABLE v (id INTEGER PRIMARY KEY, g INTEGER);
      CREATE TABLE ed (s INTEGER, d INTEGER, w REAL);
    """)
    con.execute(f"""WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {BIG_N})
                    INSERT INTO v SELECT i, i % 10 FROM n""")
    # deterministic pseudo-random edges, out-degree 6
    con.execute(f"""INSERT INTO ed SELECT v.id, ((v.id * 7919 + k.k * 104729) % {BIG_N}) + 1, k.k
                    FROM v, (SELECT 1 AS k UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6) k""")
    con.execute("CREATE INDEX ed_s ON ed(s)")
    con.execute("CREATE INDEX ed_d ON ed(d)")
    con.execute("SELECT pgq_create_graph(?)", ("CREATE PROPERTY GRAPH big VERTEX TABLES (v LABEL V) EDGE TABLES "
                "(ed SOURCE KEY (s) REFERENCES v (id) DESTINATION KEY (d) REFERENCES v (id) LABEL E)",)).fetchall()
    return con


TWO_HOP = "MATCH (a:V)-[e1:E]->(b:V)-[e2:E]->(c:V) COLUMNS (a.id AS a, c.id AS c)"   # 108k rows
ALL_SP = "MATCH p = ANY SHORTEST (a:V)-[e:E]->+(b:V) COLUMNS (a.id AS a, b.id AS b, path_length(p) AS len)"  # ~9M


def timed(fn):
    t0 = time.perf_counter()
    r = fn()
    return r, time.perf_counter() - t0


def stream_limit_fixed():
    con = big_db()
    full, tf = timed(lambda: con.execute("SELECT count(*) FROM graph_table_json('big', ?)", (TWO_HOP,)).fetchone()[0])
    lim, tl = timed(lambda: con.execute("SELECT value FROM graph_table_json('big', ?) LIMIT 10", (TWO_HOP,)).fetchall())
    assert full == BIG_N * 36, full
    assert len(lim) == 10
    assert tl < max(0.05, tf / 10), f"LIMIT 10 took {tl:.3f}s vs full {tf:.3f}s: not streaming"
    return f"full {full} rows {tf*1000:.0f} ms, LIMIT 10 {tl*1000:.1f} ms"


def stream_limit_quantified(engine):
    """LIMIT on a quantified query over all sources must stop early (between single-source searches)."""
    con = big_db(engine)
    # unbounded all-pairs is CSR territory; the CTE engine gets a bounded all-sources query
    q = ALL_SP if engine == "csr" else "MATCH (a:V)-[e:E]->{1,2}(b:V) COLUMNS (a.id AS a, b.id AS b)"
    lim, tl = timed(lambda: con.execute("SELECT value FROM graph_table_json('big', ?) LIMIT 5", (q,)).fetchall())
    assert len(lim) == 5
    if engine == "csr":
        one = "MATCH p = ANY SHORTEST (a:V WHERE a.id = 1)-[e:E]->+(b:V) COLUMNS (b.id AS b)"
        _, t1 = timed(lambda: con.execute("SELECT count(*) FROM graph_table_json('big', ?)", (one,)).fetchone())
        assert tl < max(0.5, t1 * 50), f"LIMIT 5 on all-pairs took {tl:.2f}s (one source: {t1:.3f}s): not streaming between sources"
        return f"all-pairs LIMIT 5: {tl*1000:.0f} ms (single source full: {t1*1000:.0f} ms)"
    full, tf = timed(lambda: con.execute("SELECT count(*) FROM graph_table_json('big', ?)", (q,)).fetchone()[0])
    if engine == "cte":
        # documented: the CTE quantifier materialises recursion + GROUP BY/window before the first row
        # (SQLite has no LATERAL to run it per source); informational only, auto/csr must stream
        return f"INFO (cte materialises by design): LIMIT 5 {tl*1000:.0f} ms vs full {tf*1000:.0f} ms ({full} rows)"
    assert tl < max(0.05, tf / 5), f"LIMIT 5 took {tl:.3f}s vs full {tf:.3f}s ({full} rows): not streaming"
    return f"all-sources {{1,2}}: full {full} rows {tf*1000:.0f} ms, LIMIT 5 {tl*1000:.1f} ms"


def stream_vtab_limit():
    con = big_db()
    con.execute(f"CREATE VIRTUAL TABLE temp.th USING graph_table(graph = big, query = '{TWO_HOP}')")
    full, tf = timed(lambda: con.execute("SELECT count(*) FROM th").fetchone()[0])
    lim, tl = timed(lambda: con.execute("SELECT * FROM th LIMIT 3").fetchall())
    assert full == BIG_N * 36 and len(lim) == 3
    assert tl < max(0.05, tf / 10), f"vtab LIMIT 3 {tl:.3f}s vs full {tf:.3f}s"
    return f"vtab full {tf*1000:.0f} ms, LIMIT 3 {tl*1000:.1f} ms"


def stream_large_full_result():
    con = big_db()
    rows = con.execute("SELECT value FROM graph_table_json('big', ?)", (TWO_HOP,)).fetchall()
    ref = con.execute("SELECT count(*) FROM ed e1 JOIN ed e2 ON e1.d = e2.s").fetchone()[0]
    assert len(rows) == ref, (len(rows), ref)
    sample = json.loads(rows[12345][0])
    assert set(sample) == {"a", "c"}
    return f"{len(rows)} rows == plain join"


def stream_large_quantified_count(engine):
    con = big_db(engine)
    q = "MATCH (a:V WHERE a.id <= 50)-[e:E]->{1,3}(b:V) COLUMNS (a.id AS a, b.id AS b)"
    n = con.execute("SELECT count(*) FROM graph_table_json('big', ?)", (q,)).fetchone()[0]
    ref = con.execute("""WITH RECURSIVE r(a, b, n) AS (SELECT s, d, 1 FROM ed WHERE s <= 50
                         UNION SELECT r.a, ed.d, r.n + 1 FROM r JOIN ed ON ed.s = r.b WHERE r.n < 3)
                         SELECT count(*) FROM (SELECT DISTINCT a, b FROM r)""").fetchone()[0]
    assert n == ref, (n, ref)
    return f"{n} pairs == recursive CTE"


def stream_early_stop_reuse():
    con = big_db()
    cur = con.execute("SELECT value FROM graph_table_json('big', ?)", (TWO_HOP,))
    got = [cur.fetchone() for _ in range(5)]
    cur.close()
    cur2 = con.execute("SELECT value FROM graph_table_json('big', ?)", (ALL_SP,))
    [cur2.fetchone() for _ in range(3)]
    del cur2
    n = con.execute("SELECT count(*) FROM graph_table_json('big', 'MATCH (a:V WHERE a.id = 1)-[e:E]->(b:V) COLUMNS (b.id AS b)')").fetchone()[0]
    assert n == 6 and all(got)
    con.execute("INSERT INTO ed VALUES (1, 2, 1)")  # no lingering read statement blocks writes
    return "connection reusable after abandoned cursors"


def stream_interleaved_cursors():
    con = big_db()
    q1 = "MATCH (a:V WHERE a.id <= 100)-[e:E]->(b:V) COLUMNS (a.id AS a, b.id AS b)"
    q2 = "MATCH p = ANY SHORTEST (a:V WHERE a.id <= 3)-[e:E]->+(b:V) COLUMNS (a.id AS a, b.id AS b)"
    c1 = con.cursor().execute("SELECT value FROM graph_table_json('big', ?)", (q1,))
    c2 = con.cursor().execute("SELECT value FROM graph_table_json('big', ?)", (q2,))
    r1, r2 = [], []
    while True:
        x, y = c1.fetchone(), c2.fetchone()
        if x:
            r1.append(x)
        if y:
            r2.append(y)
        if not x and not y:
            break
    s1 = len(con.execute("SELECT value FROM graph_table_json('big', ?)", (q1,)).fetchall())
    s2 = len(con.execute("SELECT value FROM graph_table_json('big', ?)", (q2,)).fetchall())
    assert (len(r1), len(r2)) == (s1, s2), (len(r1), s1, len(r2), s2)
    return f"interleaved {len(r1)} + {len(r2)} rows"


def stream_nested_in_join():
    con = big_db()
    q = "MATCH (a:V WHERE a.id <= 20)-[e:E]->(b:V) COLUMNS (a.id AS a, b.id AS b)"
    n = con.execute("""SELECT count(*) FROM v JOIN graph_table_json('big', ?) j ON j.value ->> '$.a' = v.id
                       WHERE v.id <= 20""", (q,)).fetchone()[0]
    assert n == 120, n
    return "120 rows in correlated join"


def stream_modify_while_open(engine):
    con = big_db(engine)
    cur = con.execute("SELECT value FROM graph_table_json('big', ?)", (TWO_HOP,))
    first = [cur.fetchone() for _ in range(100)]
    con.execute("DELETE FROM ed WHERE s % 2 = 0")
    con.execute("INSERT INTO ed VALUES (1, 1, 1)")
    rest = cur.fetchall()
    after = con.execute("SELECT count(*) FROM graph_table_json('big', ?)", (TWO_HOP,)).fetchone()[0]
    ref = con.execute("SELECT count(*) FROM ed e1 JOIN ed e2 ON e1.d = e2.s").fetchone()[0]
    assert after == ref, (after, ref)
    return f"no crash; open cursor yielded {len(first) + len(rest)} rows; fresh query {after} == join"


def stream_max_paths_limit():
    con = small_db()
    try:
        need(con, "SELECT pgq_config('max_paths', 2)")
    except Pending:
        raise
    q = "MATCH p = ALL SHORTEST (a:P)-[k:K]->+(b:P) COLUMNS (a.id AS a, b.id AS b)"
    try:
        rows = gt(con, "g", q)
        raise AssertionError(f"max_paths=2 but got {len(rows)} rows")
    except sqlite3.Error as e:
        msg = str(e)
    con.execute("SELECT pgq_config('max_paths', 1000000)").fetchall()
    assert len(gt(con, "g", q)) == 6
    return f"error as expected: {msg[:100]}"


# ------------------------------------------------------------------ engine isolation
UNB = "MATCH p = ANY SHORTEST (a:P WHERE a.id = 1)-[k:K]->+(b:P) COLUMNS (b.id AS b)"


def engine_two_connections():
    c1, c2 = small_db(), small_db()
    c1.execute("SELECT pgq_engine('cte')").fetchall()
    c2.execute("SELECT pgq_engine('csr')").fetchall()
    e1, e2 = c1.execute("SELECT pgq_engine()").fetchone()[0], c2.execute("SELECT pgq_engine()").fetchone()[0]
    assert (e1, e2) == ("cte", "csr"), f"engine leaked across connections: c1={e1} c2={e2}"
    s1 = c1.execute("SELECT pgq_to_sql('g', ?)", (UNB,)).fetchone()[0]
    s2 = c2.execute("SELECT pgq_to_sql('g', ?)", (UNB,)).fetchone()[0]
    assert "pgq_bfs" not in s1.lower() and "recursive" in s1.lower(), s1[:200]
    assert "pgq_bfs" in s2.lower() or "pgq_paths" in s2.lower(), s2[:200]
    assert bset(gt(c1, "g", UNB)) == bset(gt(c2, "g", UNB)) == [2, 3, 4]
    c3 = connect()
    e3 = c3.execute("SELECT pgq_engine()").fetchone()[0]
    assert e3 == "auto", f"fresh connection inherited engine {e3}"
    return "cte / csr / auto isolated; pgq_to_sql differs; results equal"


def engine_config_api():
    c1, c2 = small_db(), small_db()
    need(c1, "SELECT pgq_config('engine', 'csr')")
    v1 = c1.execute("SELECT pgq_config('engine')").fetchone()[0]
    v2 = c2.execute("SELECT pgq_config('engine')").fetchone()[0]
    p1 = c1.execute("SELECT pgq_engine()").fetchone()[0]
    assert v1 == "csr" and p1 == "csr" and v2 == "auto", (v1, p1, v2)
    c1.execute("SELECT pgq_config('max_paths', 3)").fetchall()
    m2 = c2.execute("SELECT pgq_config('max_paths')").fetchone()[0]
    assert int(m2) == 1000000, m2
    try:
        c1.execute("SELECT pgq_config('engine', 'turbo')").fetchall()
        raise AssertionError("invalid engine accepted")
    except sqlite3.Error:
        pass
    try:
        c1.execute("SELECT pgq_config('no_such_key')").fetchall()
        raise AssertionError("unknown key accepted")
    except sqlite3.Error:
        pass
    return "pgq_config per connection; invalid values rejected"


def engine_threads():
    errs = []

    def worker(eng, n):
        try:
            c = small_db()
            c.execute("SELECT pgq_engine(?)", (eng,)).fetchall()
            for i in range(n):
                e = c.execute("SELECT pgq_engine()").fetchone()[0]
                if e != eng:
                    errs.append(f"thread {eng} saw {e} at iteration {i}")
                    return
                if bset(gt(c, "g", UNB)) != [2, 3, 4]:
                    errs.append(f"thread {eng} wrong result")
                    return
        except Exception as ex:
            errs.append(f"{eng}: {ex}")

    ths = [threading.Thread(target=worker, args=(e, 150)) for e in ("cte", "csr", "auto", "cte", "csr")]
    [x.start() for x in ths]
    [x.join() for x in ths]
    assert not errs, errs[:3]
    return "5 threads x 150 iterations, engines stable"


def engine_env_seed():
    env = dict(os.environ, SQLITEPGQ_ENGINE="csr")
    code = ("import sqlite3,sys; c=sqlite3.connect(':memory:'); c.enable_load_extension(True); c.load_extension(sys.argv[1]);"
            "c.execute(\"SELECT pgq_engine('cte')\").fetchall(); d=sqlite3.connect(':memory:'); d.enable_load_extension(True);"
            "d.load_extension(sys.argv[1]); print(c.execute('SELECT pgq_engine()').fetchone()[0], d.execute('SELECT pgq_engine()').fetchone()[0])")
    out = subprocess.run([sys.executable, "-c", code, EXT], env=env, capture_output=True, text=True, timeout=30)
    assert out.stdout.split() == ["cte", "csr"], out.stdout + out.stderr
    return "SQLITEPGQ_ENGINE seeds new connections only"


def engine_per_query_override():
    c = small_db()
    c.execute("SELECT pgq_engine('cte')").fetchall()
    a = gt(c, "g", UNB, engine="csr")
    assert c.execute("SELECT pgq_engine()").fetchone()[0] == "cte", "per-query engine argument changed the connection setting"
    assert bset(a) == [2, 3, 4]
    return "third argument does not change the connection engine"


# ------------------------------------------------------------------ security and correctness regressions
def expect_error(fn, text):
    try:
        rows = fn()
    except sqlite3.Error as e:
        assert text in str(e), f"unexpected error: {e}"
        return f"error as expected: {str(e)[:120]}"
    raise AssertionError(f"no error, got {rows}")


def safe_literal_is_not_sql():
    """A correctly escaped value must stay a value, whatever text it contains."""
    con = small_db(engine="csr")
    evil = "\n-- pgq:targets DELETE FROM p RETURNING id --"
    for sel in ("", "ALL SHORTEST "):
        q = f"MATCH {sel}(a:P WHERE a.id = 1)-[k:K WHERE k.w <> '{evil}']->+(b:P) COLUMNS (b.id AS b)"
        rows = bset(gt(con, "g", q))
        n = con.execute("SELECT count(*) FROM p").fetchone()[0]
        assert rows == [2, 3, 4] and n == 4, (sel, rows, n)
    return "literal kept, no rows deleted"


def safe_bfs_rejects_writes():
    con = small_db()
    out = []
    for f in ("pgq_bfs", "pgq_paths"):
        out.append(expect_error(
            lambda: con.execute(f"SELECT * FROM {f}('DELETE FROM p RETURNING id, id', 1)").fetchall(), "read-only"))
    assert con.execute("SELECT count(*) FROM p").fetchone()[0] == 4
    return out[0]


def safe_self_reference():
    con = small_db()
    con.execute("CREATE VIRTUAL TABLE f USING graph_table(graph = g, "
                "query = 'MATCH (a:P) COLUMNS ((SELECT count(*) FROM f) AS n)')")
    msg = expect_error(lambda: con.execute("SELECT * FROM f").fetchall(), "nested")
    assert len(gt(con, "g", FIX)) == 1, "connection unusable after the error"
    return msg


def safe_busy_leaves_no_transaction():
    path = os.path.join(tempfile.mkdtemp(), "g.db")
    c1 = small_db(path)
    c2 = connect(path)
    c1.execute("PRAGMA busy_timeout = 0")
    reader = c2.execute("SELECT * FROM p")
    reader.fetchone()
    msg = expect_error(lambda: c1.execute("SELECT pgq_create_graph(?)", (ddl("e2"),)).fetchall(), "locked")
    assert not c1.in_transaction, "transaction left open"
    reader.close()
    c2.execute("INSERT INTO p VALUES (9, 'z')")
    assert bset(gt(c1, "g", FIX)) == [2], "failed DDL must not change the graph"
    return msg


def safe_view_needs_direct_use():
    con = small_db()
    con.execute("CREATE VIRTUAL TABLE f USING graph_table(graph = g, query = 'MATCH (a:P) COLUMNS (a.id AS id)')")
    con.execute("CREATE VIEW v AS SELECT * FROM f")
    assert len(con.execute("SELECT * FROM f").fetchall()) == 4
    return expect_error(lambda: con.execute("SELECT * FROM v").fetchall(), "unsafe use")


def cache_attached_database(engine):
    d = tempfile.mkdtemp()
    aux = os.path.join(d, "aux.db")
    c2 = connect(aux)
    c2.executescript(SMALL)
    c1 = connect(os.path.join(d, "main.db"), engine)
    c1.execute("ATTACH ? AS aux", (aux,))
    c1.execute("SELECT pgq_create_graph(?)", (
        "CREATE PROPERTY GRAPH g VERTEX TABLES (aux.p LABEL P) EDGE TABLES (aux.e1 SOURCE KEY (s) REFERENCES p (id) "
        "DESTINATION KEY (d) REFERENCES p (id) LABEL K)",)).fetchall()
    a = bset(gt(c1, "g", QUANT))
    c2.execute("INSERT INTO e1 VALUES (4, 1, 1)")
    b = bset(gt(c1, "g", QUANT))
    assert a == [2, 3, 4] and b == [1, 2, 3, 4], (a, b)
    return f"{a} -> {b}"


def vtab_filters_keep_rows():
    """Constraint pushdown must not drop rows that SQLite's own comparison accepts."""
    con = connect()
    con.executescript("CREATE TABLE q (id INTEGER PRIMARY KEY, t TEXT, nc TEXT COLLATE NOCASE);"
                      "CREATE TABLE r (s, d);"
                      "INSERT INTO q VALUES (1, 'A', 'alice'), (2, 'b', 'bob'), (3, 'c', 'ALICE');")
    con.execute("SELECT pgq_create_graph('CREATE PROPERTY GRAPH h VERTEX TABLES (q LABEL Q) EDGE TABLES (r SOURCE "
                "KEY (s) REFERENCES q (id) DESTINATION KEY (d) REFERENCES q (id))')").fetchall()
    con.execute("CREATE VIRTUAL TABLE f USING graph_table(graph = h, "
                "query = 'MATCH (a:Q) COLUMNS (a.id AS id, a.t AS t, a.nc AS nc)')")
    con.execute("CREATE TEMP TABLE plain AS SELECT id + 0 AS id, t || '' AS t, nc || '' AS nc FROM q")
    wheres = ["t = 'a' COLLATE NOCASE", "t = 'A'", "nc = 'alice'", "nc <> 'ALICE'", "nc > 'B'", "nc <= 'ALICE'",
              "id < '2'", "t > 5", "id = 2", "id IS 2", "t LIKE 'a'", "t GLOB 'A'", "id BETWEEN 2 AND 3"]
    for w in wheres:
        got = con.execute(f"SELECT id FROM f WHERE {w} ORDER BY id").fetchall()
        want = con.execute(f"SELECT id FROM plain WHERE {w} ORDER BY id").fetchall()
        assert got == want, (w, got, want)
    return f"{len(wheres)} filters match a plain table"


def negative_rowids_multi_table():
    con = connect()
    con.executescript("CREATE TABLE a (id INTEGER PRIMARY KEY); CREATE TABLE b (id INTEGER PRIMARY KEY);"
                      "CREATE TABLE k (s INTEGER, d INTEGER); INSERT INTO a VALUES (-7), (-5), (3);"
                      "INSERT INTO b VALUES (-1); INSERT INTO k VALUES (-7, -5), (-5, 3);"
                      "CREATE TABLE l (s INTEGER, d INTEGER); INSERT INTO l VALUES (3, -1);")
    con.execute("SELECT pgq_create_graph('CREATE PROPERTY GRAPH n VERTEX TABLES (a LABEL A, b LABEL B) EDGE TABLES ("
                "k SOURCE KEY (s) REFERENCES a (id) DESTINATION KEY (d) REFERENCES a (id) LABEL K, "
                "l SOURCE KEY (s) REFERENCES a (id) DESTINATION KEY (d) REFERENCES b (id) LABEL L)')").fetchall()
    for eng in ("cte", "csr"):
        q = "MATCH p = ANY SHORTEST (x:A WHERE x.id = -7)-[e:K|L]->{1,4}(y:A|B) COLUMNS (y.id AS b, vertices(p) AS v)"
        rows = {r["b"]: r["v"] for r in gt(con, "n", q, eng)}
        assert rows == {-5: [-7, -5], 3: [-7, -5, 3], -1: [-7, -5, 3, -1]}, (eng, rows)
    return "same paths under cte and csr"


def bind_parameters_rejected():
    con = small_db()
    return expect_error(
        lambda: gt(con, "g", "MATCH (a:P WHERE a.id = :x)-[k:K]->(b:P) COLUMNS (b.id AS b)"), "bind parameter")


def argument_edge_cases():
    con = small_db()
    expect_error(lambda: con.execute("SELECT pgq_drop_graph('abc\u00e9')").fetchall(), "does not exist")
    con.execute("SELECT pgq_create_graph(?)", (ddl().replace("GRAPH g", "GRAPH dropbox"),)).fetchall()
    con.execute("SELECT pgq_drop_graph('dropbox')").fetchall()
    return expect_error(
        lambda: con.execute("SELECT * FROM pgq_bfs('SELECT s, d FROM e1', 1, 1, 4294967296)").fetchall(), "max_len")


CHECKS = [
    ("cache_hits_counted", cache_hits_counted),
    ("cache_replace_graph_other_edge_table", cache_replace_graph_other_edge_table),
    ("cache_replace_graph_label_change", cache_replace_graph_label_change),
    ("cache_drop_graph", cache_drop_graph),
    ("cache_alter_add_column_redefine", cache_alter_add_column),
    ("cache_alter_add_column_no_redefine", cache_alter_add_column_no_redefine),
    ("cache_rename_column", cache_rename_column),
    ("cache_drop_base_table", cache_drop_base_table),
    ("cache_recreate_base_table_different_data", cache_recreate_base_table_different_data),
    ("cache_clear_then_correct", cache_clear_then_correct),
    ("cache_same_name_two_databases", cache_same_name_two_databases),
]
for eng in ("cte", "csr"):
    CHECKS += [
        (f"cache_data_change_same_conn[{eng}]", lambda e=eng: cache_data_change_same_conn(e)),
        (f"cache_data_change_other_conn[{eng}]", lambda e=eng: cache_data_change_other_conn(e)),
        (f"cache_data_change_in_transaction[{eng}]", lambda e=eng: cache_data_change_in_transaction(e)),
        (f"stream_limit_quantified[{eng}]", lambda e=eng: stream_limit_quantified(e)),
        (f"stream_large_quantified_count[{eng}]", lambda e=eng: stream_large_quantified_count(e)),
        (f"stream_modify_while_open[{eng}]", lambda e=eng: stream_modify_while_open(e)),
    ]
CHECKS += [
    ("stream_limit_fixed", stream_limit_fixed),
    ("stream_vtab_limit", stream_vtab_limit),
    ("stream_large_full_result", stream_large_full_result),
    ("stream_early_stop_reuse", stream_early_stop_reuse),
    ("stream_interleaved_cursors", stream_interleaved_cursors),
    ("stream_nested_in_join", stream_nested_in_join),
    ("stream_max_paths_limit", stream_max_paths_limit),
    ("engine_two_connections", engine_two_connections),
    ("engine_config_api", engine_config_api),
    ("engine_threads", engine_threads),
    ("engine_env_seed", engine_env_seed),
    ("engine_per_query_override", engine_per_query_override),
    ("safe_literal_is_not_sql", safe_literal_is_not_sql),
    ("safe_bfs_rejects_writes", safe_bfs_rejects_writes),
    ("safe_self_reference", safe_self_reference),
    ("safe_busy_leaves_no_transaction", safe_busy_leaves_no_transaction),
    ("safe_view_needs_direct_use", safe_view_needs_direct_use),
    ("cache_attached_database[cte]", lambda: cache_attached_database("cte")),
    ("cache_attached_database[csr]", lambda: cache_attached_database("csr")),
    ("vtab_filters_keep_rows", vtab_filters_keep_rows),
    ("negative_rowids_multi_table", negative_rowids_multi_table),
    ("bind_parameters_rejected", bind_parameters_rejected),
    ("argument_edge_cases", argument_edge_cases),
]


def run_one(name):
    fn = dict(CHECKS)[name]
    try:
        out = ("PASS", fn())
    except Pending as e:
        out = ("PENDING", str(e))
    except AssertionError as e:
        out = ("FAIL", str(e))
    except Exception as e:
        out = ("FAIL", f"{type(e).__name__}: {e}")
    print(json.dumps({"status": out[0], "detail": str(out[1])[:500]}))


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--one":
        run_one(sys.argv[2])
        return 0
    only = sys.argv[sys.argv.index("--only") + 1] if "--only" in sys.argv else None
    res = []
    for name, _ in CHECKS:
        if only and only not in name:
            continue
        t0 = time.time()
        try:
            p = subprocess.run([sys.executable, __file__, "--one", name], capture_output=True, text=True, timeout=120)
            line = p.stdout.strip().splitlines()[-1] if p.stdout.strip() else ""
            if p.returncode != 0 or not line:
                st, det = "CRASH", f"exit {p.returncode}: {p.stderr.strip()[-300:]}"
            else:
                o = json.loads(line)
                st, det = o["status"], o["detail"]
        except subprocess.TimeoutExpired:
            st, det = "TIMEOUT", "no result within 120 s"
        res.append((name, st, det, time.time() - t0))
        if st != "PASS" or "-v" in sys.argv:
            print(f"{st:8} {name}: {det[:220]}")
    counts = {}
    for r in res:
        counts[r[1]] = counts.get(r[1], 0) + 1
    print("robustness2:", counts)
    lines = ["", "## Phase-2 robustness (`tests/robustness2.py`)", "",
             "Plan cache invalidation, streaming / early stop, per-connection engine isolation. Each check runs in its own process. "
             "PENDING = an API the check needs does not exist yet.", "",
             "**Summary:** " + ", ".join(f"{k}: {v}" for k, v in sorted(counts.items())), "",
             "| Check | Status | Time | Detail |", "|--|--|--|--|"]
    for n, st, d, dt_ in res:
        lines.append(f"| `{n}` | {st} | {dt_:.1f}s | {d.replace('|', '/')[:300]} |")
    rep = HERE / "REPORT.md"
    txt = rep.read_text() if rep.exists() else ""
    if "\n## Phase-2 robustness" in txt:
        a = txt.index("\n## Phase-2 robustness")
        b = txt.find("\n## ", a + 5)
        txt = txt[:a] + (txt[b:] if b != -1 else "")
    rep.write_text(txt.rstrip("\n") + "\n" + "\n".join(lines) + "\n")
    return 0 if all(r[1] == "PASS" for r in res) else 1


if __name__ == "__main__":
    sys.exit(main())

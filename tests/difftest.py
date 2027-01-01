#!/usr/bin/env python3
"""Differential test harness: DuckDB + duckpgq (reference) vs SQLite + sqlitepgq.

Usage: tests/.venv/bin/python tests/difftest.py [--ext PATH] [--filter SUBSTR] [--report PATH] [-v]

Each corpus case (tests/corpus/queries.pgq) is the text inside GRAPH_TABLE(<graph> ...).
- DuckDB:  FROM GRAPH_TABLE (<graph> <text>)
- SQLite:  SELECT value FROM graph_table_json('<graph>', '<text>')   (one JSON object per row)
Result sets are normalized and compared as sorted multisets (order-insensitive).
"""
import argparse
import datetime as dt
import decimal
import json
import os
import re
import sqlite3
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
CORPUS = HERE / "corpus"
DATASETS = {
    "snb": ("social.sql", "social.graph.sql"),
    "school": ("school.sql", "school.graph.sql"),
    "rnd": ("random.sql", "random.graph.sql"),
    "wgraph": ("weighted.sql", "weighted.graph.sql"),
}
CORPUS_FILES = ["queries.pgq", "paths.pgq", "weighted.pgq"]
ENGINE = None  # third argument of graph_table_json, set by --engine
TIMEOUT_S = 15


def parse_corpus(path):
    cases, cur, body = [], None, []
    for line in path.read_text().splitlines():
        m = re.match(r"^--\s*(name|graph|tags|source|note|expect|expect-error|ref-query|oracle|spec):\s*(.*)$", line)
        if m:
            key, val = m.group(1), m.group(2).strip()
            if key == "name":
                if cur:
                    cur["query"] = "\n".join(body).strip()
                    cases.append(cur)
                cur, body = {"name": val, "tags": [], "note": ""}, []
            elif cur is not None:
                cur[key] = [t.strip() for t in val.split(",")] if key == "tags" else val
            continue
        if cur is not None and not line.startswith("--"):
            body.append(line)
    if cur:
        cur["query"] = "\n".join(body).strip()
        cases.append(cur)
    return cases


def split_sql(text):
    text = "\n".join(l for l in text.splitlines() if not l.strip().startswith("--"))
    return [s.strip() for s in text.split(";") if s.strip()]


def norm(v):
    if isinstance(v, bool):
        return int(v)
    if isinstance(v, decimal.Decimal):
        v = float(v)
    if isinstance(v, float):
        return int(v) if v.is_integer() else round(v, 9)
    if isinstance(v, (dt.date, dt.datetime, dt.time)):
        return str(v)
    if isinstance(v, (list, tuple)):
        return tuple(norm(x) for x in v)
    if isinstance(v, dict):
        return tuple(sorted((k, norm(x)) for k, x in v.items()))
    return v


def sort_key(row):
    return tuple((0, "") if x is None else (1, repr(type(x).__name__ in ("int", "float")), str(x)) for x in row)


# ---------------------------------------------------------------- DuckDB
def duck_setup():
    import duckdb
    con = duckdb.connect()
    con.execute("INSTALL duckpgq FROM community")
    con.execute("LOAD duckpgq")
    try:
        con.execute("SET active_grammar_extensions = ['duckpgq']")
    except Exception:
        pass
    for g, (schema, graph) in DATASETS.items():
        for st in split_sql((CORPUS / schema).read_text()):
            con.execute(st)
        try:
            con.execute((CORPUS / graph).read_text())
        except Exception:
            pass  # graphs using SQLitePGQ-only DDL (e.g. COST) are brute-force-oracle only
    return con


def run_with_timeout(fn, interrupt):
    timer = threading.Timer(TIMEOUT_S, interrupt)
    timer.start()
    try:
        return fn()
    finally:
        timer.cancel()


def duck_query(con, graph, q):
    sql = f"FROM GRAPH_TABLE ({graph}\n{q}\n)"
    def go():
        cur = con.execute(sql)
        cols = [d[0] for d in cur.description]
        return cols, cur.fetchall()
    return run_with_timeout(go, con.interrupt)


# ---------------------------------------------------------------- SQLite
def find_ext(explicit):
    cands = [explicit] if explicit else []
    cands += [str(ROOT / "target/release/libsqlitepgq.dylib"), str(ROOT / "target/debug/libsqlitepgq.dylib"),
              str(ROOT / "target/release/libsqlitepgq.so")]
    for c in cands:
        if c and os.path.exists(c):
            return c
    return None


def sqlite_setup(ext):
    con = sqlite3.connect(":memory:", check_same_thread=False)
    con.enable_load_extension(True)
    con.load_extension(ext)
    setup_errors = {}
    for g, (schema, graph) in DATASETS.items():
        con.executescript((CORPUS / schema).read_text())
        ddl = (CORPUS / graph).read_text()
        try:
            con.execute("SELECT pgq_create_graph(?)", (ddl,)).fetchall()
        except Exception as e:
            try:  # older builds without COST support: keep the graph usable for the other cases
                con.execute("SELECT pgq_create_graph(?)", (re.sub(r"\s+COST\s+\w+", "", ddl),)).fetchall()
            except Exception:
                setup_errors[g] = f"pgq_create_graph failed: {e}"
    return con, setup_errors


MAX_ROWS = int(os.environ.get("DIFFTEST_MAX_ROWS", "500000"))


def sqlite_query(con, graph, q):
    deadline = [time.time() + TIMEOUT_S]
    con.set_progress_handler(lambda: 1 if time.time() > deadline[0] else 0, 10000)
    try:
        try:
            if ENGINE:
                cur = con.execute("SELECT value FROM graph_table_json(?, ?, ?)", (graph, q, ENGINE))
            else:
                cur = con.execute("SELECT value FROM graph_table_json(?, ?)", (graph, q))
        except sqlite3.OperationalError as e:
            if "no such column: value" not in str(e):
                raise
            cur = con.execute("SELECT * FROM graph_table_json(?, ?)", (graph, q))
        raw = []
        for r in cur:
            raw.append(r[0])
            if len(raw) > MAX_ROWS:
                raise sqlite3.OperationalError(f"difftest row cap of {MAX_ROWS} rows exceeded")
    finally:
        con.set_progress_handler(None, 0)
    rows, cols = [], None
    for r in raw:
        obj = json.loads(r) if isinstance(r, str) else r
        if isinstance(obj, dict):
            if cols is None:
                cols = list(obj.keys())
            rows.append(tuple(obj.get(c) for c in cols) if list(obj.keys()) == cols
                        else tuple(obj.values()))
        elif isinstance(obj, list):
            rows.append(tuple(obj))
        else:
            rows.append((obj,))
    return cols or [], rows


class SqliteWorker:
    """Runs the SQLite side in a child process so a panic/segfault in the extension is reported as CRASH."""
    def __init__(self, ext):
        self.ext = ext
        self.start()

    def start(self):
        import subprocess
        self.p = subprocess.Popen([sys.executable, __file__, "--worker", self.ext], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.hello = json.loads(self.p.stdout.readline() or '{"crash": true}')

    def call(self, msg):
        try:
            self.p.stdin.write(json.dumps(msg) + "\n")
            self.p.stdin.flush()
            line = self.p.stdout.readline()
        except BrokenPipeError:
            line = ""
        if not line:
            err = self.p.stderr.read()[-500:] if self.p.poll() is not None else ""
            rc = self.p.wait()
            self.start()
            return {"crash": f"worker died (exit {rc}): {err.strip()}"}
        return json.loads(line)


def worker_main(ext):
    global ENGINE
    ENGINE = os.environ.get("DIFFTEST_ENGINE") or None
    try:
        con, setup_err = sqlite_setup(ext)
        # memory guards (shared machine): cap SQLite's heap, optionally lower pgq max_paths
        con.execute(f"PRAGMA hard_heap_limit = {int(os.environ.get('DIFFTEST_HEAP_LIMIT', str(1 << 30)))}")
        if os.environ.get("DIFFTEST_MAX_PATHS"):
            con.execute("SELECT pgq_config('max_paths', ?)", (int(os.environ["DIFFTEST_MAX_PATHS"]),)).fetchall()
        try:
            ver = con.execute("SELECT pgq_version()").fetchone()[0]
        except Exception as e:
            ver = f"(pgq_version failed: {e})"
        print(json.dumps({"version": ver, "setup_err": setup_err}), flush=True)
    except Exception as e:
        print(json.dumps({"version": None, "setup_err": {"*": f"load failed: {e}"}}), flush=True)
        return
    for line in sys.stdin:
        m = json.loads(line)
        try:
            cols, rows = sqlite_query(con, m["graph"], m["query"])
            out = {"cols": cols, "rows": rows}
        except Exception as e:
            out = {"err": f"{type(e).__name__}: {str(e).splitlines()[0][:300] if str(e) else ''}"}
        print(json.dumps(out, default=str), flush=True)


def run_brute(c, r, worker, setup_err, plain, pathoracle, duck):
    spec = json.loads(c["spec"])
    # does the reference accept it? (informational; brute force is the oracle)
    try:
        duck_query(duck, c["graph"], c["query"])
        ref = "DuckPGQ accepts it"
    except Exception as e:
        ref = "DuckPGQ: " + str(e).splitlines()[0][:80]
    if not worker:
        r["status"], r["detail"] = "SKIP", "extension not built"
        return r
    if c["graph"] in setup_err or "*" in setup_err:
        r["status"], r["detail"] = "FAIL", setup_err.get(c["graph"]) or setup_err["*"]
        return r
    out = worker.call({"graph": c["graph"], "query": c["query"]})
    if "crash" in out:
        r["status"], r["detail"] = "CRASH", out["crash"][:400]
        return r
    if "err" in out:
        r["status"], r["detail"] = "ERROR-BRUTE", "SQLite: " + out["err"]
        return r
    cols = out["cols"]
    rows = [dict(zip(cols, x)) for x in out["rows"]]
    try:
        ok, detail, n = pathoracle.check(plain, spec, cols, rows)
    except Exception as e:
        r["status"], r["detail"] = "ORACLE-ERROR", f"{type(e).__name__}: {e}"
        return r
    r["status"] = "PASS-BRUTE" if ok else "FAIL-BRUTE"
    r["detail"] = f"oracle {n} rows, sqlite {len(rows)} rows" + (f"; {detail}" if detail else "") + f" ({ref})"
    if not ok:
        r["got"] = fmt_rows(sorted((tuple(norm(v) for v in x) for x in out["rows"]), key=sort_key), 8)
    return r


# ---------------------------------------------------------------- compare
def compare(dcols, drows, scols, srows):
    d = sorted((tuple(norm(v) for v in r) for r in drows), key=sort_key)
    s = sorted((tuple(norm(v) for v in r) for r in srows), key=sort_key)
    notes = []
    if scols and [c.lower() for c in dcols] != [c.lower() for c in scols]:
        if sorted(c.lower() for c in dcols) == sorted(c.lower() for c in scols):
            # reorder sqlite columns to duck order
            idx = [[c.lower() for c in scols].index(c.lower()) for c in dcols]
            s = sorted((tuple(r[i] for i in idx) for r in s), key=sort_key)
            notes.append("column order differs")
        elif srows:
            notes.append(f"column names differ: duck={dcols} sqlite={scols}")
    return d == s, d, s, notes


def fmt_rows(rows, limit=12):
    out = [repr(r) for r in rows[:limit]]
    if len(rows) > limit:
        out.append(f"... ({len(rows)} rows)")
    return "; ".join(out) if out else "(empty)"


def run_case(c, worker, setup_err, plain, duck, duck_cache):
    import pathoracle
    r = dict(c)
    if c.get("oracle") == "brute":
        return run_brute(c, r, worker, setup_err, plain, pathoracle, duck)
    want_err = c.get("expect-error", "").lower() == "true"
    if c["name"] not in duck_cache:
        try:
            duck_cache[c["name"]] = ("ok", duck_query(duck, c["graph"], c.get("ref-query") or c["query"]))
        except Exception as e:
            duck_cache[c["name"]] = ("err", f"DuckDB: {type(e).__name__}: {str(e).splitlines()[0][:300]}")
    kind, val = duck_cache[c["name"]]
    dcols = drows = None
    if kind == "ok":
        dcols, drows = val
        r["duck"] = f"{len(drows)} rows"
    else:
        r["referr"] = val
        if not want_err:
            if "expect" not in c:
                r["status"], r["detail"] = "REF-ERROR", val
                return r
            drows = [tuple(x) for x in json.loads(c["expect"])]
            r["oracle"] = "doc"
    if not worker:
        r["status"], r["detail"] = "SKIP", "extension not built"
        return r
    if c["graph"] in setup_err or "*" in setup_err:
        r["status"], r["detail"] = "FAIL", setup_err.get(c["graph"]) or setup_err["*"]
        return r
    out = worker.call({"graph": c["graph"], "query": c["query"]})
    if "crash" in out:
        r["status"], r["detail"] = "CRASH", out["crash"][:400]
        return r
    if want_err:
        ref = "DuckPGQ also errors" if "referr" in r else f"note: DuckPGQ accepts it ({r.get('duck')})"
        if "err" in out:
            r["status"], r["detail"] = "PASS", f"SQLite error: {out['err'][:200]}; {ref}"
        else:
            r["status"], r["detail"] = "FAIL", f"expected an error, SQLite returned {len(out['rows'])} rows; {ref}"
        return r
    if "err" in out:
        r["status"] = "ERROR" + ("-DOC" if r.get("oracle") else "")
        r["detail"] = "SQLite: " + out["err"]
        return r
    scols, srows = out["cols"], [tuple(x) for x in out["rows"]]
    ok, d, s_, notes = compare(dcols or scols, drows, scols, srows)
    r["status"] = ("PASS" if ok else "FAIL") + ("-DOC" if r.get("oracle") else "")
    if r.get("oracle"):
        notes.append("oracle: documented/hand-computed rows (" + r["referr"][:120] + ")")
    r["detail"] = "; ".join(notes)
    if not ok:
        missing = [x for x in d if x not in s_]
        extra = [x for x in s_ if x not in d]
        r["detail"] = (r["detail"] + "; " if r["detail"] else "") + \
            f"duck {len(d)} rows vs sqlite {len(s_)} rows. missing in sqlite: {fmt_rows(missing, 6)}; extra in sqlite: {fmt_rows(extra, 6)}"
        r["expected"], r["got"] = fmt_rows(d), fmt_rows(s_)
    return r


GOOD = ("PASS", "PASS-DOC", "PASS-BRUTE", "REF-ERROR", "N/A-ENGINE")
BAD = ("FAIL", "ERROR", "FAIL-DOC", "ERROR-DOC", "CRASH", "FAIL-BRUTE", "ERROR-BRUTE", "ORACLE-ERROR")


def engine_na(engine, r):
    """Errors that are documented engine limitations (e.g. unbounded k-walks are CSR-only)."""
    d = (r.get("detail") or "").lower()
    return engine == "cte" and r["status"].startswith("ERROR") and ("csr" in d and ("engine" in d or "only" in d))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ext")
    ap.add_argument("--filter")
    ap.add_argument("--report", default=str(HERE / "REPORT.md"))
    ap.add_argument("-v", "--verbose", action="store_true")
    ap.add_argument("--engines", default="default,cte,csr",
                    help="comma list of default|auto|cte|csr; non-default ones are passed as graph_table_json's third argument")
    args = ap.parse_args()
    engines = [e.strip() for e in args.engines.split(",") if e.strip()]

    cases = [c for f in CORPUS_FILES if (CORPUS / f).exists() for c in parse_corpus(CORPUS / f)]
    if args.filter:
        cases = [c for c in cases if args.filter in c["name"]]
    duck = duck_setup()
    ext = find_ext(args.ext)
    plain = sqlite3.connect(":memory:")
    for g, (schema, _) in DATASETS.items():
        plain.executescript((CORPUS / schema).read_text())

    duck_cache, matrix, sversion = {}, {}, None
    for eng in engines:
        if eng == "default":
            os.environ.pop("DIFFTEST_ENGINE", None)
        else:
            os.environ["DIFFTEST_ENGINE"] = eng
        worker = SqliteWorker(ext) if ext else None
        sversion = sversion or (worker.hello.get("version") if worker else None)
        setup_err = (worker.hello.get("setup_err") or {}) if worker else {}
        res = []
        for c in cases:
            r = run_case(c, worker, setup_err, plain, duck, duck_cache)
            if engine_na(eng, r):
                r["status"] = "N/A-ENGINE"
            res.append(r)
        matrix[eng] = res
        if worker:
            worker.p.kill()

    import duckdb
    lines = [
        "# SQLitePGQ test report", "",
        f"Generated: {dt.datetime.now().strftime('%Y-%m-%d %H:%M:%S')}  ",
        f"Reference: DuckDB {duckdb.__version__} + duckpgq (community); brute-force path oracle `tests/pathoracle.py`  ",
        f"Candidate: SQLite {sqlite3.sqlite_version} + `{os.path.relpath(ext, ROOT) if ext else 'not built'}`"
        + (f" (pgq_version: {sversion})" if sversion else "") + "  ",
        f"Corpus: `tests/corpus/{{queries,paths,weighted}}.pgq` ({len(cases)} cases), each run under engines: "
        + ", ".join(f"`{e}`" for e in engines), "",
    ]
    for eng in engines:
        counts = {}
        for r in matrix[eng]:
            counts[r["status"]] = counts.get(r["status"], 0) + 1
        lines.append(f"**Summary `{eng}`:** " + ", ".join(f"{k}: {v}" for k, v in sorted(counts.items())) + "  ")
    lines += ["",
        "Status legend: PASS = identical result sets with DuckPGQ (for `expect-error` cases: SQLite rejects the query); "
        "PASS-DOC/FAIL-DOC = DuckPGQ rejects the query, compared against documented or hand-computed rows (`-- expect:`); "
        "PASS-BRUTE/FAIL-BRUTE/ERROR-BRUTE = compared with the brute-force path oracle; "
        "N/A-ENGINE = documented engine limitation (e.g. unbounded k-walks are CSR-only); "
        "ERROR = SQLite raised; CRASH = the extension killed the process; REF-ERROR = no oracle (excluded).", "",
        "| # | Case | Graph | Tags | " + " | ".join(engines) + " | Detail (first engine with a problem, else first engine) |",
        "|--|--|--|--|" + "--|" * len(engines) + "--|"]
    for i, c in enumerate(cases):
        rs = [matrix[e][i] for e in engines]
        bad = [r for r in rs if r["status"] in BAD]
        det = ((bad[0] if bad else rs[0]).get("detail") or "").replace("|", "\\|").replace("\n", " ")
        lines.append(f"| {i+1} | `{c['name']}` | {c['graph']} | {', '.join(c['tags'])} | "
                     + " | ".join(r["status"] for r in rs) + f" | {det[:300]} |")
    fails = [(e, r) for e in engines for r in matrix[e] if r["status"] in BAD]
    if fails:
        lines += ["", "## Failure details", ""]
        for e, r in fails:
            lines += [f"### {r['name']} [{e}] ({r['status']})", "", "```sql", r["query"], "```", "",
                      f"- {r.get('detail','')}"]
            if "expected" in r:
                lines += [f"- expected: {r['expected']}"]
            if "got" in r:
                lines += [f"- got (SQLitePGQ): {r['got']}"]
            lines.append("")
    Path(args.report).write_text("\n".join(lines) + "\n")
    for e in engines:
        for r in matrix[e]:
            if args.verbose or r["status"] in BAD:
                print(f"[{e}] {r['status']:11} {r['name']}: {(r.get('detail') or '')[:180]}")
    for e in engines:
        counts = {}
        for r in matrix[e]:
            counts[r["status"]] = counts.get(r["status"], 0) + 1
        print("SUMMARY", e, counts)
    return 0 if all(r["status"] in GOOD for e in engines for r in matrix[e]) else 1


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--worker":
        worker_main(sys.argv[2])
        sys.exit(0)
    sys.exit(main())

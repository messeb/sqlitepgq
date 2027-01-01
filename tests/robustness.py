#!/usr/bin/env python3
"""Robustness checks beyond the static corpus (results appended to REPORT.md by difftest-style summary).

1. mutation: change base-table data in both engines, re-run shortest-path / quantifier cases (CSR cache invalidation)
2. api: graph_table virtual table (variant B), pgq_to_sql, pgq_drop_graph, unknown graph
3. fuzz: random mutations of corpus queries must never crash the process (run in a child process)

Usage: tests/.venv/bin/python tests/robustness.py [--fuzz N]
"""
import argparse
import json
import random
import subprocess
import sys

import difftest as t

MUT_CASES = ["q04_shortest_plus", "q05_shortest_star", "q12_all_pairs_shortest", "q16_bounded_no_shortest_pairs",
             "f02_all_edges", "r06_all_pairs_shortest", "r05_pairs_1_3", "x04_unbounded_without_shortest"]
MUTATIONS = [
    "INSERT INTO Person_knows_person VALUES (5, 10, '2021-01-01', 1)",   # Hans -> Ivy: Ivy becomes reachable
    "DELETE FROM Person_knows_person WHERE person1id = 1 AND person2id = 3",
    "UPDATE Person_knows_person SET person2id = 8 WHERE person1id = 7",
    "INSERT INTO Link VALUES (1, 40, 1), (40, 2, 1)",
    "DELETE FROM Link WHERE s % 3 = 0",
]


def mutation_checks(ext):
    cases = {c["name"]: c for c in t.parse_corpus(t.CORPUS / "queries.pgq")}
    duck = t.duck_setup()
    scon, err = t.sqlite_setup(ext)
    assert not err, err
    res = []
    # warm caches first
    for n in MUT_CASES:
        t.sqlite_query(scon, cases[n]["graph"], cases[n]["query"])
    for i, m in enumerate(MUTATIONS, 1):
        duck.execute(m)
        scon.execute(m)
        scon.commit()
        for n in MUT_CASES:
            c = cases[n]
            try:
                dc, dr = t.duck_query(duck, c["graph"], c.get("ref-query") or c["query"])
                sc, sr = t.sqlite_query(scon, c["graph"], c["query"])
                ok, d, s, _ = t.compare(dc, dr, sc, sr)
                res.append((f"mut{i}:{n}", "PASS" if ok else "FAIL",
                            "" if ok else f"after `{m}`: duck {len(d)} vs sqlite {len(s)} rows; "
                            f"missing {t.fmt_rows([x for x in d if x not in s], 5)}; extra {t.fmt_rows([x for x in s if x not in d], 5)}"))
            except Exception as e:
                res.append((f"mut{i}:{n}", "ERROR", f"after `{m}`: {e}"))
    return res


def api_checks(ext):
    scon, err = t.sqlite_setup(ext)
    res = []

    def chk(name, fn):
        try:
            out = fn()
            res.append((name, "PASS", str(out)[:200]))
        except Exception as e:
            res.append((name, "FAIL", f"{type(e).__name__}: {e}"[:300]))

    def vtab():
        scon.execute("CREATE VIRTUAL TABLE temp.friends USING graph_table(graph = snb, query = "
                     "'MATCH (a:Person)-[k:Knows]->(b:Person) COLUMNS (a.firstName AS a, b.firstName AS b)')")
        rows = scon.execute("SELECT b FROM friends WHERE a = 'Jan' ORDER BY b").fetchall()
        assert [r[0] for r in rows] == ["Ali", "Bryn", "Hans", "Otto"], rows
        return rows

    def to_sql():
        s = scon.execute("SELECT pgq_to_sql('snb', 'MATCH (a:Person)-[k:Knows]->(b:Person) COLUMNS (a.id AS a, b.id AS b)')").fetchone()[0]
        n = len(scon.execute(s).fetchall())
        assert n == 13, n
        return f"generated SQL runs, {n} rows"

    def unknown_graph():
        try:
            scon.execute("SELECT * FROM graph_table_json('nope', 'MATCH (a:Person) COLUMNS (a.id AS id)')").fetchall()
        except sqlite3.Error as e:
            return f"error as expected: {e}"
        raise AssertionError("no error for unknown graph")

    def drop_recreate():
        scon.execute("SELECT pgq_drop_graph('school')").fetchall()
        try:
            scon.execute("SELECT * FROM graph_table_json('school', 'MATCH (s:Student) COLUMNS (s.id AS id)')").fetchall()
            raise AssertionError("dropped graph still queryable")
        except sqlite3.Error:
            pass
        scon.execute("SELECT pgq_create_graph(?)", ((t.CORPUS / "school.graph.sql").read_text(),)).fetchall()
        return len(scon.execute("SELECT * FROM graph_table_json('school', 'MATCH (s:Student) COLUMNS (s.id AS id)')").fetchall())

    def duplicate_graph():
        try:
            scon.execute("SELECT pgq_create_graph(?)", ((t.CORPUS / "school.graph.sql").read_text(),)).fetchall()
        except sqlite3.Error as e:
            return f"error as expected: {e}"
        raise AssertionError("creating an existing graph did not error")

    def bad_ddl_ref():
        try:
            scon.execute("SELECT pgq_create_graph('CREATE PROPERTY GRAPH bad VERTEX TABLES (NoSuchTable)')").fetchall()
        except sqlite3.Error as e:
            return f"error as expected: {e}"
        raise AssertionError("graph over a missing table accepted")

    def catalog_view():
        return scon.execute("SELECT * FROM pgq_graphs").fetchall()

    import sqlite3
    for n, f in [("vtab_variant_b", vtab), ("pgq_to_sql_executes", to_sql), ("unknown_graph_errors", unknown_graph),
                 ("drop_and_recreate", drop_recreate), ("duplicate_graph_errors", duplicate_graph),
                 ("ddl_missing_table_errors", bad_ddl_ref), ("pgq_graphs_view", catalog_view)]:
        chk(n, f)
    return res


FUZZ_TOKENS = ["(", ")", "[", "]", "-", "->", "<-", "{", "}", ",", "*", "+", "?", "|", ":", "'", "''", "WHERE",
               "MATCH", "COLUMNS", "ANY", "SHORTEST", "p =", "{0,}", "{99999999999999999999}", "{3,1}", "\x00",
               "ü", "AS", ".", "a", "k", "Person", "Knows", "NULL", ";", "--", "/*", "path_length(p)", "  "]


def fuzz(ext, n):
    rnd = random.Random(7)
    base = [c["query"] for c in t.parse_corpus(t.CORPUS / "queries.pgq")]
    w = t.SqliteWorker(ext)
    crashes, errors, ok = [], 0, 0
    for i in range(n):
        q = rnd.choice(base)
        for _ in range(rnd.randint(1, 4)):
            op = rnd.random()
            pos = rnd.randint(0, len(q))
            if op < 0.4:
                q = q[:pos] + rnd.choice(FUZZ_TOKENS) + q[pos:]
            elif op < 0.7:
                q = q[:pos] + q[pos + rnd.randint(1, 6):]
            else:
                q = q[:pos]
        g = rnd.choice(["snb", "school", "rnd"])
        out = w.call({"graph": g, "query": q})
        if "crash" in out:
            crashes.append((g, q, out["crash"]))
        elif "err" in out:
            errors += 1
        else:
            ok += 1
    return crashes, errors, ok


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--fuzz", type=int, default=2000)
    ap.add_argument("--ext")
    a = ap.parse_args()
    ext = t.find_ext(a.ext)
    lines = ["", "## Robustness checks (`tests/robustness.py`)", "", "| Check | Status | Detail |", "|--|--|--|"]
    allres = mutation_checks(ext) + api_checks(ext)
    for n, st, d in allres:
        lines.append(f"| `{n}` | {st} | {d.replace('|', '/')[:300]} |")
        if st != "PASS" or "-v" in sys.argv:
            print(st, n, d[:300])
    crashes, errs, ok = fuzz(ext, a.fuzz)
    lines += ["", f"Parser/planner fuzz: {a.fuzz} mutated queries -> {ok} ran, {errs} clean errors, **{len(crashes)} crashes**."]
    for g, q, c in crashes[:10]:
        lines += ["", f"- crash on graph `{g}`: `{json.dumps(q)}` -> {c[:200]}"]
        print("CRASH", g, json.dumps(q), c[:200])
    print(f"robustness: {sum(1 for r in allres if r[1]=='PASS')}/{len(allres)} pass; fuzz {a.fuzz}: {len(crashes)} crashes, {errs} errors, {ok} ok")
    rep = t.HERE / "REPORT.md"
    txt = rep.read_text()
    if "\n## Robustness checks" in txt:
        s = txt.index("\n## Robustness checks")
        e = txt.find("\n## Phase-2", s + 5)
        txt = txt[:s] + (txt[e:] if e != -1 else "")
    rep.write_text(txt.rstrip("\n") + "\n" + "\n".join(lines) + "\n")
    return 1 if crashes or any(r[1] != "PASS" for r in allres) else 0


if __name__ == "__main__":
    sys.exit(main())

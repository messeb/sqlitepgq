#!/usr/bin/env python3
"""Phase-2 grammar-aware + differential fuzzer for path selectors, path modes and cheapest paths.

Generates random queries from the extended grammar (selectors with k incl. 0 / huge, modes, optional PATH/PATHS
keyword, quantifiers, directions, element WHERE, COST overrides, path functions), runs them in a crash-isolating
child process under engines cte and csr, and
  - for queries with a finite, well-defined answer: compares with the brute-force oracle (tests/pathoracle.py)
  - for queries that must be rejected (k = 0, infinite results, cheapest without cost, ...): expects an error
  - for byte-mutated queries: only requires "no crash, no hang".

Usage: tests/.venv/bin/python tests/fuzz2.py [--n 3000] [--seed 11] [-v]
"""
import argparse
import json
import random
import sqlite3
import os
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import difftest as t  # noqa: E402
import pathoracle  # noqa: E402

GRAPHS = {
    "wgraph": dict(v="City", key="id", e="Road", es="src", ed="dst", lab="City", elab="Road",
                   ids=list(range(1, 14)), cost="w", cols={"w": "w", "toll": "toll"}),
    "snb": dict(v="Person", key="id", e="Person_knows_person", es="person1id", ed="person2id", lab="Person",
                elab="Knows", ids=list(range(1, 12)), cost=None, cols={"w": "weight"}),
}


def gen(rnd):
    gname = rnd.choice(list(GRAPHS))
    G = GRAPHS[gname]
    k = rnd.choice([1, 1, 2, 3, 5]) if rnd.random() > 0.04 else rnd.choice([0, 99999999999999999999])
    sel_kind = rnd.choice(["", "ANY SHORTEST", "ALL SHORTEST", "SHORTEST k", "SHORTEST k GROUPS", "ANY", "ANY k",
                           "ANY CHEAPEST", "ALL CHEAPEST", "CHEAPEST k", "ALL"])
    mode = rnd.choice(["", "", "WALK", "TRAIL", "ACYCLIC", "SIMPLE"])
    kw = rnd.choice(["", "", "PATH", "PATHS"]) if (mode or sel_kind) else ""
    d = rnd.choice(["out", "out", "in", "any"])
    lo = rnd.choice([0, 1, 1, 2])
    hi = rnd.choice([None, None, lo + 1, lo + 2, lo + 3, 5])
    if hi is not None and hi < lo:
        hi = lo
    quant = {(0, None): "*", (1, None): "+"}.get((lo, hi)) if hi is None else None
    if quant is None:
        quant = f"{{{lo},}}" if hi is None else (f"{{{lo}}}" if lo == hi else f"{{{lo},{hi}}}")
    ew = rnd.choice([None, None, "w < 5", "w >= 1"]) if G["cost"] or rnd.random() < 0.5 else None
    cost_over = rnd.choice([None, None, "toll", "w * 2"]) if gname == "wgraph" else rnd.choice([None, None, "w"])
    srcs = rnd.sample(G["ids"], rnd.choice([1, 1, 2])) if rnd.random() < 0.85 else None
    dsts = rnd.sample(G["ids"], 3) if rnd.random() < 0.2 else None
    want = ["a", "b", "len"] + [c for c in ("v", "e") if rnd.random() < 0.5]
    has_cost = bool(G["cost"] or cost_over)
    if has_cost and rnd.random() < 0.6:
        want.append("cost")
    if rnd.random() < 0.03:
        want.append("cost")  # possibly without cost -> error

    def col(name):
        return {"w": G["cols"].get("w", "w"), "toll": "toll"}[name]

    sel = sel_kind.replace("k", str(k)) if " k" in sel_kind or sel_kind.endswith("k") else sel_kind
    prefix = " ".join(x for x in (sel, mode, kw) if x)
    sw = f" WHERE a.id IN ({', '.join(map(str, srcs))})" if srcs else ""
    dw = f" WHERE b.id IN ({', '.join(map(str, dsts))})" if dsts else ""
    inner = f"r:{G['elab']}"
    if ew:
        c_, op = ew.split(" ", 1)
        inner += f" WHERE r.{col(c_)} {op}"
    if cost_over:
        inner += " COST " + " ".join(f"r.{col(x)}" if x in ("w", "toll") else x for x in cost_over.split())
    edge = {"out": f"-[{inner}]->", "in": f"<-[{inner}]-", "any": f"-[{inner}]-"}[d]
    colmap = {"a": "a.id AS a", "b": "b.id AS b", "len": "path_length(p) AS len", "cost": "path_cost(p) AS cost",
              "v": "vertices(p) AS v", "e": "edges(p) AS e"}
    q = (f"MATCH p = {prefix + ' ' if prefix else ''}(a:{G['lab']}{sw}){edge}{quant}(b:{G['lab']}{dw})\n"
         f"COLUMNS ({', '.join(colmap[c] for c in want)})")

    # ---- expected behaviour
    m = mode or "WALK"
    osel = {"": "PAIRS" if m == "WALK" else "ALL", "ALL": "ALL"}.get(sel_kind, sel_kind)
    if sel_kind == "ALL" and m == "WALK":
        osel = "ALL"
    cost_expr = None
    if cost_over:
        cost_expr = " ".join(col(x) if x in ("w", "toll") else x for x in cost_over.split())
    elif G["cost"]:
        cost_expr = G["cost"]
    spec = dict(v=G["v"], key=G["key"], e=G["e"], es=G["es"], ed=G["ed"], dir=d, min=lo, max=hi, mode=m, sel=osel, k=k,
                src=(f"id IN ({', '.join(map(str, srcs))})" if srcs else "1"),
                dst=(f"id IN ({', '.join(map(str, dsts))})" if dsts else "1"))
    if ew:
        c_, op = ew.split(" ", 1)
        spec["ew"] = f"{col(c_)} {op}"
    if cost_expr:
        spec["cost"] = cost_expr
    must_err, unknown = None, None
    cheap = "CHEAPEST" in sel_kind
    if k == 0 and " k" in sel_kind or (sel_kind.endswith("k") and k == 0):
        must_err = "k = 0"
    elif (cheap or "cost" in want) and not has_cost:
        must_err = "cost without COST"
    elif m == "WALK" and hi is None and osel == "ALL":
        must_err = "infinite ALL walks"
    if k > 10 ** 6 and not must_err:
        unknown = "huge k: either error or same as unbounded k"
        spec["k"] = 10 ** 6
    if not must_err and m == "WALK" and hi is None and osel in ("CHEAPEST k",):
        unknown = "oracle needs bound"
    if not must_err and m == "WALK" and hi is None and osel == "ALL CHEAPEST" and cost_expr and "toll" in cost_expr:
        unknown = "zero-cost cycle: infinite or error"
    if not must_err and m == "WALK" and hi is None and osel in ("SHORTEST k", "ANY k", "SHORTEST k GROUPS",
                                                               "ALL SHORTEST", "ALL CHEAPEST", "CHEAPEST k"):
        spec["_cte_may_reject"] = True
    if not must_err and lo == 0 and m in ("SIMPLE",) :
        pass
    if osel == "ALL" and m == "TRAIL" and d == "any" and hi is None and gname == "snb":
        unknown = unknown or "potentially huge"
    return gname, q, spec, want, must_err, unknown


def mutate(rnd, q):
    toks = ["SHORTEST", "CHEAPEST", "GROUPS", "TRAIL", "ACYCLIC", "SIMPLE", "WALK", "PATHS", "ANY", "ALL", "COST",
            "path_cost(p)", "{", "}", "0", "-1", "99999999999999999999", ",", "(", ")", "[", "]", "->", "<-", "|", "'", "\x00"]
    for _ in range(rnd.randint(1, 3)):
        pos = rnd.randint(0, len(q))
        op = rnd.random()
        if op < 0.5:
            q = q[:pos] + " " + rnd.choice(toks) + " " + q[pos:]
        elif op < 0.8:
            q = q[:pos] + q[pos + rnd.randint(1, 8):]
        else:
            q = q[:pos]
    return q


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--n", type=int, default=3000)
    ap.add_argument("--seed", type=int, default=11)
    ap.add_argument("-v", action="store_true")
    a = ap.parse_args()
    rnd = random.Random(a.seed)
    ext = t.find_ext(None)
    plain = sqlite3.connect(":memory:")
    for g, (schema, _) in t.DATASETS.items():
        plain.executescript((t.CORPUS / schema).read_text())
    workers = {}
    import os
    for eng in ("cte", "csr"):
        os.environ["DIFFTEST_ENGINE"] = eng
        os.environ.setdefault("DIFFTEST_MAX_PATHS", "100000")
        os.environ.setdefault("DIFFTEST_MAX_ROWS", "200000")
        os.environ.setdefault("DIFFTEST_HEAP_LIMIT", str(768 << 20))
        workers[eng] = t.SqliteWorker(ext)
    os.environ.pop("DIFFTEST_ENGINE", None)
    stats = Counter()
    issues = []
    unimpl = Counter()
    for i in range(a.n):
        eng = "cte" if i % 2 else "csr"
        gname, q, spec, want, must_err, unknown = gen(rnd)
        mutated = rnd.random() < 0.2
        if mutated:
            q = mutate(rnd, q)
        out = workers[eng].call({"graph": gname, "query": q})
        if "crash" in out:
            stats["CRASH"] += 1
            issues.append(("CRASH", eng, gname, q, out["crash"][:200]))
            continue
        if mutated:
            stats["mutated-ok" if "err" not in out else "mutated-error"] += 1
            continue
        if must_err == "infinite ALL walks" and not pathoracle.has_infinite_walks(plain, spec):
            must_err = None   # no pumpable cycle on any src->dst route: the walk set is finite, compare with the oracle
            static_inf = True   # ...but a static "infinite" rejection is also acceptable
        else:
            static_inf = False
        if must_err:
            if "err" in out:
                stats["expected-error"] += 1
            else:
                stats["MISSING-ERROR"] += 1
                issues.append(("MISSING-ERROR", eng, gname, q, f"{must_err}: got {len(out['rows'])} rows"))
            continue
        if "err" in out:
            msg = out["err"]
            kws = ("CHEAPEST", "COST", "GROUPS", "PATH", "ACYCL", "TRAIL", "SIMPLE", "WALK", "ALL", "ANY", "SHORTEST", "path_cost", "no such column: p")
            if "paths per source exceeded" in msg or "row cap of" in msg or "out of memory" in msg.lower():
                stats["resource-cap"] += 1
            elif "not implemented" in msg.lower():
                unimpl[msg.split(":")[1].strip()[:70] if ":" in msg else msg[:70]] += 1
                stats["not-implemented"] += 1
            elif unknown or (static_inf and "infinite" in msg):
                stats["error-allowed"] += 1
            elif eng == "cte" and "csr" in msg.lower() and (spec.get("_cte_may_reject") or (spec.get("max") is None and spec.get("mode", "WALK") == "WALK")):
                stats["cte-limitation"] += 1
            else:
                stats["UNEXPECTED-ERROR"] += 1
                issues.append(("UNEXPECTED-ERROR", eng, gname, q, msg[:200]))
            continue
        if unknown:
            stats["unchecked-ok"] += 1
            continue
        rows = [dict(zip(out["cols"], x)) for x in out["rows"]]
        try:
            ok, det, n = pathoracle.check(plain, spec, want, rows)
        except Exception as e:
            stats["oracle-skip"] += 1
            continue
        if ok:
            stats["match"] += 1
        else:
            stats["MISMATCH"] += 1
            issues.append(("MISMATCH", eng, gname, q, det[:300]))
    for w in workers.values():
        w.p.kill()
    print("fuzz2:", dict(stats))
    if unimpl:
        print("not implemented (top):", unimpl.most_common(6))
    seen = set()
    for kind, eng, g, q, d in issues:
        key = (kind, d[:60])
        if key in seen and not a.v:
            continue
        seen.add(key)
        print(f"{kind} [{eng}] {g}: {json.dumps(q)} -> {d}")
    # report section
    lines = ["", "## Phase-2 fuzzing (`tests/fuzz2.py`)", "",
             f"{a.n} generated queries (seed {a.seed}; 80% grammar-generated and checked against the oracle / expected errors, "
             "20% byte-mutated, crash check only), alternating engines cte / csr.", "",
             "**Result:** " + ", ".join(f"{k}: {v}" for k, v in sorted(stats.items())), ""]
    if unimpl:
        lines += ["Not implemented yet (most frequent messages): " + "; ".join(f"`{m}` x{c}" for m, c in unimpl.most_common(5)), ""]
    shown = set()
    for kind, eng, g, q, d in issues:
        key = (kind, d[:60])
        if key in shown:
            continue
        shown.add(key)
        if len(shown) > 15:
            break
        lines.append(f"- {kind} [{eng}] `{g}`: `{json.dumps(q)}` -> {d.replace('|', '/')}")
    rep = HERE / "REPORT.md"
    txt = rep.read_text() if rep.exists() else ""
    if "\n## Phase-2 fuzzing" in txt:
        s = txt.index("\n## Phase-2 fuzzing")
        e = txt.find("\n## ", s + 5)
        txt = txt[:s] + (txt[e:] if e != -1 else "")
    rep.write_text(txt.rstrip("\n") + "\n" + "\n".join(lines) + "\n")
    bad = stats["CRASH"] + stats["MISMATCH"] + stats["MISSING-ERROR"] + stats["UNEXPECTED-ERROR"]
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

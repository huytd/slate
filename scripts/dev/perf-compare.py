#!/usr/bin/env python3
"""Compare performance runs and print a Markdown table.

    scripts/dev/perf-compare.py target/perf/AB.json            # from perf-ab.sh (preferred)
    scripts/dev/perf-compare.py target/perf/BASE.json target/perf/NEW.json
    ... [--fail-on-regression]

Every timed metric is lower-is-better. Count metrics (`unit: count`) are
flagged when they change: a different corpus or different behaviour means the
comparison needs a second look.

A/B files (perf-ab.sh) hold each side's per-run medians from interleaved runs.
A metric changed only if the medians differ by the threshold (5% in-process,
10% for `app.*`) AND every new run beats (or loses to) every base run, with at
least 5 runs a side. Under no real change, complete separation happens by
chance with probability 2/C(2k,k): 1/10 for 3+3 runs (the round 4 A/A run
flagged 3 of 32 metrics), 1/126 for 5+5. CPU % moves in 0.2-point steps, so
`pct` metrics must also move by at least half a point.

Two separate perf.sh files are a weaker comparison (taken at different times
on a machine whose speed drifts): thresholds 5% / 15%, and the new median must
clear the base run's fastest sample.
"""
import json
import statistics
import sys

MIN_RUNS = 5
FLOOR = {"pct": 0.5}  # smallest absolute change worth reporting, by unit


def load(p):
    with open(p) as f:
        return json.load(f)


def fmt(v, unit):
    if unit == "count":
        return f"{int(v):,}"
    if unit == "ms" and v < 1:
        return f"{v * 1000:.0f} µs"
    return f"{v:,.2f} {unit}" if v < 100 else f"{v:,.0f} {unit}"


def words(unit):
    return ("✅ faster", "❌ slower") if unit == "ms" else ("✅ better", "❌ worse")


def ab_verdict(name, unit, base, new):
    """(delta %, verdict) from per-run medians of interleaved runs."""
    bv, nv = statistics.median(base), statistics.median(new)
    delta = (nv - bv) / bv * 100 if bv else (0.0 if nv == bv else 100.0)
    if unit == "count":
        return delta, ("" if bv == nv else "⚠️ changed")
    thr = 10 if name.startswith("app.") else 5
    better, worse = words(unit)
    if len(base) < MIN_RUNS or len(new) < MIN_RUNS:
        return delta, "≈"
    if abs(nv - bv) < FLOOR.get(unit, 0):
        return delta, "≈"
    if delta <= -thr and max(new) < min(base):
        return delta, better
    if delta >= thr and min(new) > max(base):
        return delta, worse
    return delta, "≈"


def ab_rows(data):
    base, new = data["base"], data["new"]
    rows = []
    for name in sorted(set(base) | set(new)):
        b, n = base.get(name), new.get(name)
        if b is None or n is None:
            e = b or n
            v = fmt(statistics.median(e["runs"]), e["unit"])
            rows.append((name, v if b else "—", v if n else "—", "", "🆕" if b is None else "removed"))
            continue
        delta, verdict = ab_verdict(name, n["unit"], b["runs"], n["runs"])
        spread = lambda e: f"{fmt(statistics.median(e['runs']), e['unit'])}"
        rows.append((name, spread(b), spread(n), f"{delta:+.1f}%", verdict))
    return rows


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    fail_on_reg = "--fail-on-regression" in sys.argv
    if len(args) == 1:
        data = load(args[0])
        rows = ab_rows(data)
        m = data["meta"]
        runs = max((len(e["runs"]) for e in data["new"].values()), default=0)
        print(f"A/B `{m['base'][:7]}` vs `{m['head'][:7]}{'-dirty' if m.get('dirty') else ''}` · {runs} interleaved runs a side · {m.get('cpu', '?')} × {m.get('cores', '?')} · medians of run medians\n")
        finish(rows, fail_on_reg)
        return
    if len(args) != 2:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    base, new = load(args[0]), load(args[1])
    bm, nm = base["metrics"], new["metrics"]
    rows = []
    for name in sorted(set(bm) | set(nm)):
        b, n = bm.get(name), nm.get(name)
        if b is None or n is None:
            rows.append((name, fmt(b["median"], b["unit"]) if b else "—", fmt(n["median"], n["unit"]) if n else "—", "", "🆕" if b is None else "removed"))
            continue
        unit = n["unit"]
        bv, nv = b["median"], n["median"]
        delta = (nv - bv) / bv * 100 if bv else 0.0
        if unit == "count":
            verdict = "" if bv == nv else "⚠️ changed"
        else:
            thr = 15 if name.startswith("app.") else 5
            if delta <= -thr and nv < b["min"]:
                verdict = words(unit)[0]
            elif delta >= thr and n["min"] > bv:
                verdict = words(unit)[1]
            else:
                verdict = "≈"
        rows.append((name, fmt(bv, unit), fmt(nv, unit), f"{delta:+.1f}%", verdict))

    print(f"Base `{base['meta']['label']}` vs new `{new['meta']['label']}` · {new['meta'].get('cpu', '?')} × {new['meta'].get('cores', '?')} · medians\n")
    finish(rows, fail_on_reg)


def finish(rows, fail_on_reg):
    improvements = [r[0] for r in rows if r[4].startswith("✅")]
    regressions = [r[0] for r in rows if r[4].startswith("❌")]
    print("| Metric | Base | New | Δ | |")
    print("|---|---:|---:|---:|---|")
    for r in rows:
        print("| " + " | ".join(r) + " |")
    print(f"\n{len(improvements)} improved, {len(regressions)} regressed, {len(rows) - len(improvements) - len(regressions)} unchanged/info.")
    if regressions:
        print("Regressions: " + ", ".join(regressions))
    if fail_on_reg and regressions:
        sys.exit(1)


if __name__ == "__main__":
    main()

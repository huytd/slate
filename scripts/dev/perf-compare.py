#!/usr/bin/env python3
"""Compare two scripts/dev/perf.sh result files and print a Markdown table.

    scripts/dev/perf-compare.py target/perf/BASE.json target/perf/NEW.json [--fail-on-regression]

Every timed metric is lower-is-better. A change counts only when it clears a
noise threshold: 5% for in-process benchmarks, 15% for app-level metrics
(`app.*`, which include process scheduling and software rendering). For
improvements, the new median must also be below the base run's fastest sample;
for regressions, the new fastest sample must be above the base median. Count
metrics (`unit: count`) are flagged when they change: a different corpus or
different behaviour means the comparison needs a second look.
"""
import json
import sys


def load(p):
    with open(p) as f:
        return json.load(f)


def fmt(v, unit):
    if unit == "count":
        return f"{int(v):,}"
    if unit == "ms" and v < 1:
        return f"{v * 1000:.0f} µs"
    return f"{v:,.2f} {unit}" if v < 100 else f"{v:,.0f} {unit}"


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    fail_on_reg = "--fail-on-regression" in sys.argv
    if len(args) != 2:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    base, new = load(args[0]), load(args[1])
    bm, nm = base["metrics"], new["metrics"]
    rows, regressions, improvements = [], [], []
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
                verdict = "✅ faster" if unit == "ms" else "✅ better"
                improvements.append(name)
            elif delta >= thr and n["min"] > bv:
                verdict = "❌ slower" if unit == "ms" else "❌ worse"
                regressions.append(name)
            else:
                verdict = "≈"
        rows.append((name, fmt(bv, unit), fmt(nv, unit), f"{delta:+.1f}%", verdict))

    print(f"Base `{base['meta']['label']}` vs new `{new['meta']['label']}` · {new['meta'].get('cpu', '?')} × {new['meta'].get('cores', '?')} · medians\n")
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

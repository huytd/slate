#!/usr/bin/env python3
"""chart.py BEFORE.frames AFTER.frames OUT.svg [SECONDS]: editor frames per
half second after typing starts, before vs after, as a static SVG."""
import sys

before_p, after_p, out = sys.argv[1:4]
secs = float(sys.argv[4]) if len(sys.argv) > 4 else 15
BUCKET = 0.5
n = int(secs / BUCKET)


def buckets(p):
    b = [0] * n
    for line in open(p):
        t = int(line) / 1000
        if t < secs:
            b[int(t / BUCKET)] += 1
    return b


series = [("Before", "#f47230", buckets(before_p)), ("After", "#257de0", buckets(after_p))]
W, H = 760, 340
L, R, T, B = 56, 96, 46, 48
pw, ph = W - L - R, H - T - B
ymax = max(max(s[2]) for s in series)
ymax = max(5, ((ymax + 4) // 5) * 5)
X = lambda t: L + t / secs * pw
Y = lambda v: T + ph - v / ymax * ph
INK, INK2, GRID = "#1f1f1f", "#6b6b6b", "#e7e7e7"
o = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" font-family="system-ui, -apple-system, Segoe UI, sans-serif">',
     f'<rect width="{W}" height="{H}" fill="#ffffff"/>',
     f'<text x="{L}" y="22" font-size="15" font-weight="600" fill="{INK}">Editor frames per 0.5 s after typing a line (12k-line file, highlighting complete)</text>']
# typing interval
o.append(f'<rect x="{X(0):.1f}" y="{T}" width="{X(0.5) - X(0):.1f}" height="{ph}" fill="#f2f2f2"/>')
o.append(f'<text x="{X(0) + 4:.1f}" y="{T + 14}" font-size="11" fill="{INK2}">typing</text>')
for k in range(0, 6):
    v = ymax * k / 5
    o.append(f'<line x1="{L}" x2="{L + pw}" y1="{Y(v):.1f}" y2="{Y(v):.1f}" stroke="{GRID}" stroke-width="1"/>')
    o.append(f'<text x="{L - 8}" y="{Y(v) + 4:.1f}" font-size="11" fill="{INK2}" text-anchor="end">{v:g}</text>')
for t in range(0, int(secs) + 1, 1):
    o.append(f'<text x="{X(t):.1f}" y="{T + ph + 18}" font-size="11" fill="{INK2}" text-anchor="middle">{t} s</text>')
o.append(f'<text x="{L + pw / 2:.1f}" y="{H - 8}" font-size="11" fill="{INK2}" text-anchor="middle">time since the first key</text>')
for name, color, b in series:
    pts = []
    for i, v in enumerate(b):
        pts += [f"{X(i * BUCKET):.1f},{Y(v):.1f}", f"{X((i + 1) * BUCKET):.1f},{Y(v):.1f}"]
    o.append(f'<polyline points="{" ".join(pts)}" fill="none" stroke="{color}" stroke-width="2" stroke-linejoin="round"/>')
# direct labels at the right end, nudged apart
ends = sorted(((Y(b[-1]), name, color, sum(b)) for name, color, b in series))
last = -99
for y, name, color, total in ends:
    y = max(y, last + 16)
    last = y
    o.append(f'<rect x="{L + pw + 8}" y="{y - 5:.1f}" width="10" height="10" rx="2" fill="{color}"/>')
    o.append(f'<text x="{L + pw + 22}" y="{y + 4:.1f}" font-size="12" fill="{INK}">{name}: {total}</text>')
o.append("</svg>")
open(out, "w").write("\n".join(o))
for name, _, b in series:
    print(name, sum(b), "frames;", "last frame at", max([i * BUCKET for i, v in enumerate(b) if v] or [0]), "s")

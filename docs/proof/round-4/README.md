# Round 4 proof: interleaved A/B comparison

All three tables compare **identical code**, so any verdict other than ≈ is a
false alarm. Same shared VM (Xeon @ 2.80GHz × 4).

| Comparison | Flagged | File |
|---|---:|---|
| Two `perf.sh` runs half an hour apart (round 2's method; the two sides differed only in UI code that no benchmark touches) | 12 of 30 | [`before-two-perf-sh-runs.md`](before-two-perf-sh-runs.md) |
| `perf-ab.sh`, 3 interleaved runs a side, first draft of the rule | 3 of 32 | [`aa-3-rounds.md`](aa-3-rounds.md) |
| `perf-ab.sh`, 5 interleaved runs a side, final rule | 1 of 32 | [`aa-5-rounds.md`](aa-5-rounds.md) ([raw runs](aa-5-rounds.json)) |

In the 5-round run, both sides were byte-identical binaries (same md5), so the
one flag (`doc.find_all.huge`, +7%: base runs 121–123 ms, new runs 124–160 ms)
is noise between processes. With the final rule the 3-round data flags nothing:
fewer than 5 runs a side never count.

Why 5: a metric is "changed" only if every run on one side beats every run on
the other (and the medians differ by the threshold). For identical code that
happens by chance with probability 2/C(2k,k): 1 in 10 for 3+3 runs, which is
the 3 of 32 above, and 1 in 126 for 5+5.

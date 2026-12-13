#!/usr/bin/env python3
"""Tests for perf-compare.py's verdicts:  python3 scripts/dev/test_perf_compare.py"""
import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location("perf_compare", pathlib.Path(__file__).with_name("perf-compare.py"))
pc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pc)


class AbVerdict(unittest.TestCase):
    def v(self, base, new, name="doc.x", unit="ms"):
        return pc.ab_verdict(name, unit, base, new)[1]

    def test_noise_is_not_a_change(self):
        self.assertEqual(self.v([10.0, 11.0, 9.5, 10.0, 11.0], [10.5, 9.8, 10.9, 10.5, 9.8]), "≈")

    def test_consistent_large_shift_is_a_change(self):
        self.assertEqual(self.v([10.0, 10.4, 9.9, 10.0, 10.4], [8.0, 8.3, 7.9, 8.0, 8.3]), "✅ faster")
        self.assertEqual(self.v([8.0, 8.3, 7.9, 8.0, 8.3], [10.0, 10.4, 9.9, 10.0, 10.4]), "❌ slower")

    def test_large_shift_with_overlapping_runs_is_not_trusted(self):
        self.assertEqual(self.v([10.0, 14.0, 9.0, 10.0, 14.0], [8.0, 12.0, 8.5, 8.0, 12.0]), "≈")

    def test_consistent_shift_below_threshold_is_not_reported(self):
        self.assertEqual(self.v([10.0, 10.1, 10.05, 10.0, 10.1], [9.8, 9.85, 9.82, 9.8, 9.85]), "≈")

    def test_app_metrics_use_a_wider_threshold(self):
        base, new = [100.0, 101.0, 100.5, 100.0, 101.0], [93.0, 93.5, 94.0, 93.0, 93.5]  # -7%: enough in-process, not for app.*
        self.assertEqual(self.v(base, new, "doc.x"), "✅ faster")
        self.assertEqual(self.v(base, new, "app.x"), "≈")

    def test_counts_to_zero(self):
        self.assertEqual(self.v([5.0, 5.0, 5.0, 5.0, 5.0], [0.0, 0.0, 0.0, 0.0, 0.0], "app.idle_renders", "renders"), "✅ better")
        self.assertEqual(self.v([0.0, 0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0, 0.0], "app.idle_renders", "renders"), "≈")

    def test_info_counts_flag_any_change(self):
        self.assertEqual(self.v([7.0, 7.0], [7.0, 7.0], unit="count"), "")
        self.assertEqual(self.v([7.0, 7.0], [8.0, 8.0], unit="count"), "⚠️ changed")

    def test_too_few_runs_are_never_trusted(self):
        self.assertEqual(self.v([10.0], [5.0]), "≈")
        # 3 runs a side separate by chance 1 time in 10: not enough.
        self.assertEqual(self.v([10.0, 10.4, 9.9], [8.0, 8.3, 7.9]), "≈")

    def test_cpu_percent_needs_half_a_point(self):
        # The round 4 A/A run: 1.0% vs 1.2%, separated, +20%, but one tick of resolution.
        self.assertEqual(self.v([1.0] * 5, [1.2, 1.4, 1.2, 1.2, 1.4], "app.idle_cpu", "pct"), "≈")
        self.assertEqual(self.v([5.2] * 5, [1.0, 1.2, 1.0, 1.0, 1.2], "app.idle_cpu", "pct"), "✅ better")


if __name__ == "__main__":
    unittest.main()

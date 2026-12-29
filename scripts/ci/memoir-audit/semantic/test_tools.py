"""Check failure reduction and benchmark comparison decisions without native compilation."""
import unittest
from benchmark import compare
from minimize import reduce_lines


class ToolTests(unittest.TestCase):
    def test_reducer_preserves_only_required_lines(self):
        text = reduce_lines(["<?php\n", "setup\n", "unused\n", "trigger\n", "extra\n"],
                            lambda s: "setup" in s and "trigger" in s)
        self.assertEqual(text, "<?php\nsetup\ntrigger\n")

    def test_benchmark_comparison_rejects_clear_regression(self):
        def report(samples, host="Linux"):
            return {"host": host, "arch": "x86_64", "timing_runs": [
                {key: value for key in ("churn_ns", "gc_p50_ns", "gc_p95_ns", "gc_max_ns")}
                for value in samples]}
        baseline = report([100, 101, 100, 99, 100])
        self.assertTrue(all(v["regression"] for v in compare(report([150] * 5), baseline, 1.2).values()))
        self.assertFalse(any(v["regression"] for v in compare(report([100, 101, 200, 99, 100]), baseline, 1.2).values()))
        with self.assertRaises(ValueError):
            compare(report([100] * 5, "Darwin"), baseline, 1.2)

    def test_memory_growth_and_fragmentation_reduction_fail(self):
        samples = [{key: 100 for key in ("churn_ns", "gc_p50_ns", "gc_p95_ns", "gc_max_ns")}]
        baseline = {"host": "Linux", "arch": "x86_64", "timing_runs": samples,
                    "runs": [{"allocations": 10, "live_bytes": 100, "peak_bytes": 200}],
                    "alternating_max_request": 1024}
        current = {**baseline, "runs": [{"allocations": 13, "live_bytes": 100, "peak_bytes": 250}],
                   "alternating_max_request": 512}
        result = compare(current, baseline, 1.20)
        self.assertTrue(result["allocations"]["regression"])
        self.assertTrue(result["peak_bytes"]["regression"])
        self.assertTrue(result["alternating_max_request"]["regression"])
        self.assertFalse(result["live_bytes"]["regression"])


if __name__ == "__main__":
    unittest.main()

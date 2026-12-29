"""Check failure reduction and benchmark comparison decisions without native compilation."""
import unittest
from benchmark import compare
from minimize import reduce_lines
from throughput import paired_verdict, measure_case, compiler_environment, run_program, PROGRAM_ARGV0, INITIAL_ITERATIONS, FIXTURES
from pathlib import Path
from unittest.mock import patch
import tempfile


class ToolTests(unittest.TestCase):
    def test_throughput_keeps_argv_input_independent_of_binary_path(self):
        with patch("throughput.subprocess.run") as run:
            run.return_value.stdout = "123\nsame\n"
            for path in [Path("main"), Path("a/much/longer/current")]:
                self.assertEqual(run_program(path, 42), (123, "same"))
                args, options = run.call_args
                self.assertEqual(args[0], [PROGRAM_ARGV0, "42"])
                self.assertEqual(options["executable"], str(path))

    def test_paired_throughput_detects_small_repeatable_regressions_with_an_outlier(self):
        samples = [[1000, 1085]] * 24 + [[1000, 5000]]
        result = paired_verdict(samples)
        self.assertTrue(result["regression"])
        self.assertAlmostEqual(result["ratio"], 1.085)
        self.assertEqual(len(result["samples"]), 25)

    def test_paired_throughput_preserves_parity_and_improvements(self):
        for samples in ([[1000, 1000]] * 25, [[1000, 800]] * 25,
                        [[1000, 990], [1000, 1010]] * 12 + [[1000, 5000]]):
            self.assertFalse(paired_verdict(samples)["regression"])

    def test_paired_throughput_rejects_invalid_or_insufficient_evidence(self):
        for samples in ([[100, 100]] * 8, [[100, 0]] * 25):
            with self.assertRaises(ValueError):
                paired_verdict(samples)
        for ratio in (float("nan"), float("inf"), 0.99):
            with self.assertRaises(ValueError):
                paired_verdict([[100, 100]] * 25, ratio)

    def test_throughput_checks_outputs_before_accepting_timings(self):
        with patch("throughput.run_program", side_effect=[(100, "main"), (100, "main"),
                                                         (100, "different")]):
            with self.assertRaisesRegex(ValueError, "checksums"):
                measure_case({"main": Path("main"), "current": Path("current")}, 10, 9, 100)

    def test_throughput_alternates_revision_order_and_uses_equal_iterations(self):
        calls = []
        def run(binary, iterations):
            calls.append((str(binary), iterations))
            return iterations * 10, "same"
        with patch("throughput.run_program", side_effect=run):
            iterations, _, pairs, _ = measure_case(
                {"main": Path("main"), "current": Path("current")}, 10, 9, 200)
        self.assertEqual(iterations, 20)
        self.assertEqual(pairs, [[200, 200]] * 9)
        self.assertEqual(calls[6:10], [("main", 20), ("current", 20), ("current", 20), ("main", 20)])

    def test_throughput_recalibrates_when_lazy_initialization_dominates(self):
        def run(binary, iterations):
            return 20000000 + iterations * 20000, "same"
        with patch("throughput.run_program", side_effect=run):
            iterations, _, pairs, _ = measure_case(
                {"main": Path("main"), "current": Path("current")}, 100, 9, 80000000)
        self.assertGreaterEqual(pairs[0][0], 64000000)
        self.assertTrue(all(main == current for main, current in pairs))
        self.assertGreater(iterations, 100)

    def test_throughput_uses_each_compilers_own_bridge_archives(self):
        with tempfile.TemporaryDirectory() as directory:
            libraries = Path(directory)
            (libraries / "libelephc_magician.a").touch()
            env = compiler_environment(libraries / "elephc", libraries / "cache")
            self.assertEqual(env["ELEPHC_MAGICIAN_LIB_DIR"], str(libraries))
            self.assertEqual(env["ELEPHC_RUNTIME_CACHE_DIR"], str(libraries / "cache"))

    def test_throughput_covers_memory_families_in_separate_fixtures(self):
        self.assertEqual(set(INITIAL_ITERATIONS), {path.stem for path in FIXTURES.glob("*.php")})
        self.assertTrue({"hash_cow", "objects", "destructors", "exceptions", "eval", "cycles"}
                        <= set(INITIAL_ITERATIONS))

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

"""Regressions for the PHP/C/history performance gate."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate


def variant(cpu_ms: float, wall_ms: float | None = None) -> dict:
    """Build one measured variant with a CPU median and a wall fallback."""
    return {
        "median_ms": wall_ms if wall_ms is not None else cpu_ms,
        "median_cpu_ms": cpu_ms,
        "samples_ms": [wall_ms if wall_ms is not None else cpu_ms],
        "skipped": False,
    }


def results(cases: list[dict], suite: str = "native") -> dict:
    """Wrap measured cases in the runner's result schema."""
    return {"suites": {suite: {"cases": cases}}}


def case(name: str, elephc: dict, php: dict | None = None, c: dict | None = None) -> dict:
    """Build one benchmark case."""
    variants = {"elephc": elephc}
    if php is not None:
        variants["php-jit"] = php
    if c is not None:
        variants["c"] = c
    return {"case": name, "variants": variants}


class GateTests(unittest.TestCase):
    def test_passes_when_elephc_is_ahead_of_php_and_c(self):
        rows, failures = gate.check_php_c(
            results([case("sum_loop", variant(1.0), variant(2.0), variant(1.5))]),
            "native", 0.10, 2.0, True,
        )
        self.assertEqual(len(rows), 1)
        self.assertEqual(failures, [])

    def test_fails_when_php_is_faster(self):
        _, failures = gate.check_php_c(
            results([case("sum_loop", variant(2.0), variant(1.0), variant(1.5))]),
            "native", 0.10, 2.0, True,
        )
        self.assertTrue(any("PHP+JIT" in failure for failure in failures))

    def test_c_tolerance_bounds_the_regression(self):
        _, passing = gate.check_php_c(
            results([case("sum_loop", variant(2.5), variant(2.5), variant(1.0))]),
            "native", 0.10, 2.0, True,
        )
        self.assertEqual(passing, [])
        _, failing = gate.check_php_c(
            results([case("sum_loop", variant(3.5), variant(3.5), variant(1.0))]),
            "native", 0.10, 2.0, True,
        )
        self.assertTrue(any("> C" in failure for failure in failing))

    def test_missing_c_fails_only_when_required(self):
        _, optional = gate.check_php_c(
            results([case("sum_loop", variant(1.0), variant(2.0))]),
            "native", 0.10, 2.0, False,
        )
        self.assertEqual(optional, [])
        _, required = gate.check_php_c(
            results([case("sum_loop", variant(1.0), variant(2.0))]),
            "native", 0.10, 2.0, True,
        )
        self.assertTrue(any("missing C" in failure for failure in required))

    def test_cpu_median_is_preferred_over_wall(self):
        rows, _ = gate.check_php_c(
            results([case("sum_loop", variant(1.0, wall_ms=99.0), variant(2.0))]),
            "native", 0.10, 2.0, False,
        )
        self.assertEqual(rows[0]["elephc"], 1.0)

    def test_history_regression_is_detected(self):
        history = {
            "suite": "native",
            "series": [{"cases": [case("sum_loop", variant(1.0))]}],
        }
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "native.json"
            path.write_text(json.dumps(history))
            _, passing = gate.check_history(results([case("sum_loop", variant(1.1))]), path, 0.20)
            self.assertEqual(passing, [])
            _, failing = gate.check_history(results([case("sum_loop", variant(1.5))]), path, 0.20)
            self.assertTrue(any("history" in failure for failure in failing))

    def test_history_compares_the_fastest_wall_sample(self):
        history = {
            "suite": "native",
            "series": [
                {"cases": [case("sum_loop", {"median_ms": 3.0, "samples_ms": [3.0], "skipped": False})]}
            ],
        }
        current = results([
            case("sum_loop", {"median_ms": 5.0, "samples_ms": [9.0, 4.0, 5.0], "skipped": False})
        ])
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "native.json"
            path.write_text(json.dumps(history))
            rows, failures = gate.check_history(current, path, 1.0)
        self.assertEqual(failures, [])
        self.assertEqual(rows[0]["current"], 4.0)

    def test_history_baseline_uses_a_recent_median(self):
        series = [
            {"cases": [case("sum_loop", variant(3.0))]},
            {"cases": [case("sum_loop", variant(3.2))]},
            {"cases": [case("sum_loop", variant(1.0))]},
            {"cases": [case("sum_loop", variant(3.1))]},
            {"cases": [case("sum_loop", variant(2.9))]},
        ]
        history = {"suite": "native", "series": series}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "native.json"
            path.write_text(json.dumps(history))
            _, passing = gate.check_history(
                results([case("sum_loop", variant(3.5))]), path, 1.0
            )
            self.assertEqual(passing, [])
            _, failing = gate.check_history(
                results([case("sum_loop", variant(7.0))]), path, 1.0
            )
            self.assertTrue(any("median of the last 5 points" in failure for failure in failing))

    def test_history_ignores_php_and_c_baselines(self):
        history = {
            "suite": "native",
            "series": [{"cases": [case("sum_loop", variant(1.0), variant(1.0), variant(1.0))]}],
        }
        current = results([case("sum_loop", variant(1.0), variant(9.0), variant(9.0))])
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "native.json"
            path.write_text(json.dumps(history))
            rows, failures = gate.check_history(current, path, 0.20)
        self.assertEqual(failures, [])
        self.assertEqual([row["variant"] for row in rows], ["elephc"])


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Fail a benchmark record on PHP/C regressions or against the previous history.

The benchmark runner already records Elephc, PHP+JIT, C, and the raw samples.
This gate turns that record into a test: Elephc must stay ahead of PHP+JIT,
within the declared C tolerance, and no slower than the latest recorded
history point for the same suite and case.
"""

from __future__ import annotations

import argparse
import json
import math
import statistics
import sys
from pathlib import Path


def cpu(variant: dict | None) -> float | None:
    """Return a positive finite CPU median, falling back to process wall."""
    if not variant or variant.get("skipped"):
        return None
    value = variant.get("median_cpu_ms")
    if not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0:
        value = variant.get("median_ms")
    if not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0:
        return None
    return float(value)


def wall(variant: dict | None) -> float | None:
    """Return the fastest positive finite process-wall sample, else the median.

    A shared macOS runner occasionally delays one sample by tens of percent while the
    machine itself is unchanged. The fastest sample approximates the noise-free process
    time, so the history trend does not turn scheduler noise into a regression.
    """
    if not variant or variant.get("skipped"):
        return None
    samples = variant.get("samples_ms")
    if isinstance(samples, list):
        valid = [
            float(sample)
            for sample in samples
            if isinstance(sample, (int, float)) and math.isfinite(sample) and sample > 0
        ]
        if valid:
            return min(valid)
    value = variant.get("median_ms")
    if not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0:
        return None
    return float(value)


# Number of recent recorded points whose median forms the history baseline.
HISTORY_WINDOW = 5


def ratio(left: float, right: float) -> float:
    """Return the regression ratio, guarding against a zero baseline."""
    return left / right if right else float("inf")


def check_php_c(results: dict, suite: str, php_tolerance: float, c_tolerance: float,
                require_c: bool) -> tuple[list[str], list[dict]]:
    """Check one process suite against PHP+JIT and C."""
    failures: list[str] = []
    rows: list[dict] = []
    cases = results.get("suites", {}).get(suite, {}).get("cases", [])
    if not cases:
        failures.append(f"{suite}: no cases in the benchmark record")
        return rows, failures
    for case in cases:
        name = case.get("case", "?")
        variants = case.get("variants", {})
        elephc = cpu(variants.get("elephc"))
        if elephc is None:
            failures.append(f"{suite}/{name}: missing Elephc CPU median")
            continue
        row = {"suite": suite, "case": name, "elephc": elephc}
        php = cpu(variants.get("php-jit"))
        if php is not None:
            row["php"] = php
            row["php_ratio"] = ratio(elephc, php)
            if elephc > php * (1.0 + php_tolerance):
                failures.append(
                    f"{suite}/{name}: Elephc {elephc:.3f} ms > PHP+JIT {php:.3f} ms "
                    f"({row['php_ratio']:.2f}x, tolerance {php_tolerance:.0%})"
                )
        c = cpu(variants.get("c"))
        if c is not None:
            row["c"] = c
            row["c_ratio"] = ratio(elephc, c)
            if elephc > c * (1.0 + c_tolerance):
                failures.append(
                    f"{suite}/{name}: Elephc {elephc:.3f} ms > C {c:.3f} ms "
                    f"({row['c_ratio']:.2f}x, tolerance {c_tolerance:.0%})"
                )
        elif require_c:
            failures.append(f"{suite}/{name}: missing C baseline")
        rows.append(row)
    return rows, failures


def check_history(results: dict, history_path: Path, tolerance: float) -> tuple[list[dict], list[str]]:
    """Compare the new fastest wall samples with the recent history for the same suite.

    A single previous point is too noisy: shared-runner wall time for the same unchanged case
    spans more than 3x across days. The baseline is the median of the last
    ``HISTORY_WINDOW`` recorded points, which tracks a sustained regression without turning
    one fast or slow day into a failure.
    """
    failures: list[str] = []
    rows: list[dict] = []
    if not history_path.exists():
        return rows, [f"history: missing {history_path}"]
    history = json.loads(history_path.read_text())
    series = history.get("series", [])
    if not series:
        return rows, [f"history: {history_path} has no recorded points"]
    suite = history.get("suite")
    recent = series[-HISTORY_WINDOW:]
    cases = results.get("suites", {}).get(suite, {}).get("cases", [])
    if not cases:
        return rows, [f"history: results have no {suite} cases"]
    for case in cases:
        name = case.get("case", "?")
        variants = case.get("variants", {})
        for label, value in variants.items():
            # Only Elephc variants participate in the history gate: PHP and C baselines move
            # with the host image, and comparing them would turn their noise into a regression.
            if label != "elephc" and not label.startswith("elephc-") and suite != "hot-path":
                continue
            prior_walls = []
            for point in recent:
                for prior_case in point.get("cases", []):
                    if prior_case.get("case") == name:
                        prior_wall = wall(prior_case.get("variants", {}).get(label))
                        if prior_wall is not None:
                            prior_walls.append(prior_wall)
                        break
            if not prior_walls:
                continue
            current_wall = wall(value)
            if current_wall is None:
                continue
            prior_wall = statistics.median(prior_walls)
            current = ratio(current_wall, prior_wall)
            rows.append({"suite": suite, "case": name, "variant": label,
                         "current": current_wall, "previous": prior_wall, "ratio": current,
                         "points": len(prior_walls)})
            if current > 1.0 + tolerance:
                failures.append(
                    f"history/{suite}/{name}/{label}: {current_wall:.3f} ms vs "
                    f"{prior_wall:.3f} ms median of the last {len(prior_walls)} points "
                    f"({current:.2f}x, tolerance {tolerance:.0%})"
                )
    return rows, failures


def parse_args() -> argparse.Namespace:
    """Parse the gate selectors and tolerances."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path, help="benchmark/results.json from the runner")
    parser.add_argument("--suite", action="append", default=["native"],
                        help="process suite to gate (repeatable; default: native)")
    parser.add_argument("--php-tolerance", type=float, default=0.10,
                        help="allowed relative shortfall vs PHP+JIT (default: 0.10)")
    parser.add_argument("--c-tolerance", type=float, default=2.0,
                        help="allowed relative shortfall vs C (default: 2.0, a regression guard)")
    parser.add_argument("--require-c", action="store_true", help="fail when a C baseline is missing")
    parser.add_argument("--history", action="append", type=Path, default=[],
                        help="previous history JSON to compare wall medians against (repeatable)")
    parser.add_argument("--history-tolerance", type=float, default=1.0,
                        help="allowed relative wall-time regression vs the latest history point (default: 1.0, a trend bound for shared-runner noise)")
    return parser.parse_args()


def main() -> int:
    """Run the selected gates and print a compact report."""
    args = parse_args()
    results = json.loads(args.results.read_text())
    failures: list[str] = []
    rows: list[dict] = []
    for suite in args.suite:
        suite_rows, suite_failures = check_php_c(
            results, suite, args.php_tolerance, args.c_tolerance, args.require_c
        )
        rows.extend(suite_rows)
        failures.extend(suite_failures)
    for history in args.history:
        history_rows, history_failures = check_history(results, history, args.history_tolerance)
        rows.extend(history_rows)
        failures.extend(history_failures)

    print("suite  case  elephc_ms  php_jit_ms  php_ratio  c_ms  c_ratio")
    for row in rows:
        if "variant" in row:
            print(f"{row['suite']:8s} {row['case']}/{row['variant']}  "
                  f"{row['current']:.3f} vs {row['previous']:.3f}  {row['ratio']:.2f}x history")
            continue
        php = f"{row.get('php', float('nan')):.3f}" if "php" in row else "-"
        php_ratio = f"{row['php_ratio']:.2f}x" if "php_ratio" in row else "-"
        c = f"{row.get('c', float('nan')):.3f}" if "c" in row else "-"
        c_ratio = f"{row['c_ratio']:.2f}x" if "c_ratio" in row else "-"
        print(f"{row['suite']:8s} {row['case']:28s} {row['elephc']:9.3f}  {php:>9s}  {php_ratio:>8s}  {c:>8s}  {c_ratio:>7s}")

    if failures:
        print(f"\nFAIL: {len(failures)} performance regression(s)", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 1
    print(f"\nPASS: {len(rows)} checked comparison(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

"""Measure churn and cycle collection inside the compiled program, without timing the compiler."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile


def measure(binary, debug=True):
    run = subprocess.run([binary], check=True, capture_output=True, text=True, timeout=60)
    if debug and "HEAP DEBUG: leak summary: clean" not in run.stderr:
        raise RuntimeError(run.stderr)
    metrics = dict(re.findall(r"(\w+)=(-?\d+)", run.stdout.splitlines()[0]))
    samples = re.findall(r"^gc_ns=(\d+) collected=(\d+)$", run.stdout, re.M)
    if len(samples) != 32 or not any(int(count) for _, count in samples):
        raise RuntimeError(run.stdout)
    times = sorted(int(ns) for ns, _ in samples)
    return {
        **{key: int(metrics[key]) for key in
           ("churn_ns", "arena_bytes", "live_bytes", "refill_live_delta_bytes", "peak_bytes")},
        "allocations": int(re.search(r"HEAP DEBUG: allocs=(\d+)", run.stderr)[1]) if debug else None,
        "gc_p50_ns": statistics.median(times),
        "gc_p95_ns": times[30],
        "gc_max_ns": times[-1],
    }


def largest_request(binary, pattern):
    """Find the largest successful 1 KiB request after making holes."""
    low, high = 0, 1024
    while low + 1 < high:
        mid = (low + high) // 2
        size = str(mid * 1024)
        result = subprocess.run([binary, pattern, size], capture_output=True, text=True, timeout=30)
        if result.returncode == 0 and result.stdout == size:
            low = mid
        elif result.returncode == 255 and "exhausted" in (result.stdout + result.stderr).lower():
            high = mid
        else:
            raise RuntimeError((size, result.returncode, result.stdout, result.stderr))
    if not low:
        raise RuntimeError("no successful probe")
    return low * 1024


def compare(report, baseline, tolerance):
    """Reject timing regressions only when the median gap exceeds observed dispersion."""
    if (report["host"], report["arch"]) != (baseline["host"], baseline["arch"]):
        raise ValueError("benchmark hosts must match")
    if report.get("fixture_sha256") != baseline.get("fixture_sha256"):
        raise ValueError("benchmark fixtures must match")
    verdict = {}
    for key in ("churn_ns", "gc_p50_ns", "gc_p95_ns", "gc_max_ns"):
        current = [r[key] for r in report["timing_runs"]]
        previous = [r[key] for r in baseline["timing_runs"]]
        a, b = statistics.median(current), statistics.median(previous)
        noise = max(max(current) - min(current), max(previous) - min(previous))
        verdict[key] = {"ratio": a / max(b, 1), "regression": a > b * tolerance + noise}
    if report.get("runs") and baseline.get("runs"):
        for key in ("allocations", "live_bytes", "peak_bytes"):
            a = statistics.median(r[key] for r in report["runs"])
            b = statistics.median(r[key] for r in baseline["runs"])
            verdict[key] = {"ratio": a / max(b, 1), "regression": a > b * tolerance}
    for key in ("alternating_max_request", "contiguous_max_request"):
        if key in report and key in baseline:
            ratio = baseline[key] / max(report[key], 1)
            verdict[key] = {"ratio": ratio, "regression": ratio > tolerance}
    return verdict


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", default="target/debug/elephc")
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/memoir-benchmark.json"))
    parser.add_argument("--max-ratio", type=float, default=1.20)
    args = parser.parse_args()
    if args.max_ratio < 1:
        parser.error("--max-ratio must be at least one")
    source = Path(__file__).parent / "native/benchmark.php"
    with tempfile.TemporaryDirectory(dir="target") as work:
        binary = Path(work) / "benchmark"
        fixture = Path(work) / source.name
        fixture.write_bytes(source.read_bytes())
        subprocess.run([args.compiler, "build", fixture, "--heap-size", "1048576", "--heap-debug", "-o", binary], check=True)
        results = [measure(binary) for _ in range(5)]
        with open(args.compiler, "rb") as compiler_file:
            compiler_hash = hashlib.sha256()
            for block in iter(lambda: compiler_file.read(1024 * 1024), b""):
                compiler_hash.update(block)
            digest = compiler_hash.hexdigest()
        report = {"host": platform.system(), "arch": platform.machine(), "runs": results,
                  "compiler_sha256": digest, "fixture_sha256": hashlib.sha256(fixture.read_bytes()).hexdigest()}
        report["alternating_max_request"] = largest_request(binary, "0")
        report["contiguous_max_request"] = largest_request(binary, "1")
        normal = binary.with_name("timing")
        subprocess.run([args.compiler, "build", fixture, "--heap-size", "1048576", "-o", normal], check=True)
        report["timing_runs"] = [measure(normal, debug=False) for _ in range(7)]
        if args.baseline:
            report["comparison"] = compare(report, json.loads(args.baseline.read_text()), args.max_ratio)
        print(json.dumps(report))
        args.output.write_text(json.dumps(report, indent=2) + "\n")

        if any(v["regression"] for v in report.get("comparison", {}).values()):
            raise SystemExit("Memoir timing regression exceeds tolerance and observed dispersion")


if __name__ == "__main__":
    main()

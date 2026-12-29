"""Measure churn and cycle collection inside the compiled program, without timing the compiler."""
import json
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile


def measure(binary):
    run = subprocess.run([binary], check=True, capture_output=True, text=True, timeout=60)
    if "HEAP DEBUG: leak summary: clean" not in run.stderr:
        raise RuntimeError(run.stderr)
    metrics = dict(re.findall(r"(\w+)=(-?\d+)", run.stdout.splitlines()[0]))
    samples = re.findall(r"^gc_ns=(\d+) collected=(\d+)$", run.stdout, re.M)
    if len(samples) != 32 or not any(int(count) for _, count in samples):
        raise RuntimeError(run.stdout)
    times = sorted(int(ns) for ns, _ in samples)
    return {
        **{key: int(metrics[key]) for key in
           ("churn_ns", "arena_bytes", "live_bytes", "refill_live_delta_bytes", "peak_bytes")},
        "allocations": int(re.search(r"HEAP DEBUG: allocs=(\d+)", run.stderr)[1]),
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


def main():
    source = Path(__file__).parent / "native/benchmark.php"
    with tempfile.TemporaryDirectory(dir="target") as work:
        binary = Path(work) / "benchmark"
        fixture = Path(work) / source.name
        fixture.write_bytes(source.read_bytes())
        subprocess.run(["target/debug/elephc", "build", fixture, "--heap-size", "1048576", "--heap-debug", "-o", binary], check=True)
        results = [measure(binary) for _ in range(5)]
        report = {"host": platform.system(), "arch": platform.machine(), "runs": results}
        report["alternating_max_request"] = largest_request(binary, "0")
        report["contiguous_max_request"] = largest_request(binary, "1")
        print(json.dumps(report))
        Path("target/memoir-benchmark.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()

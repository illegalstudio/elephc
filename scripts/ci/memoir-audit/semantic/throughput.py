"""Compare independent memory workloads with alternating main/PR execution pairs."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import statistics
import subprocess
import tempfile


FIXTURES = Path(__file__).parent / "native/throughput"
PROGRAM_ARGV0 = "memoir-throughput"
INITIAL_ITERATIONS = {
    "scalar": 120000, "strings": 40000, "packed_cow": 30000,
    "hash_cow": 30000, "objects": 20000, "destructors": 20000, "references": 60000,
    "exceptions": 10000, "cycles": 400, "eval": 500, "dynamic_eval": 500,
    "eval_storage": 100, "reflection": 500,
}


def paired_verdict(samples, maximum_ratio=1.03):
    """Keep every sample and bootstrap paired ratios instead of masking a gap with the range."""
    if len(samples) < 9 or any(a <= 0 or b <= 0 for a, b in samples):
        raise ValueError("need at least nine positive main/current timing pairs")
    if not math.isfinite(maximum_ratio) or maximum_ratio < 1:
        raise ValueError("maximum ratio must be finite and at least one")
    ratios = [b / a for a, b in samples]
    rng = random.Random(137)
    bootstrap = sorted(statistics.median(rng.choices(ratios, k=len(ratios))) for _ in range(5000))
    interval = [bootstrap[125], bootstrap[4874]]
    return {
        "ratio": statistics.median(ratios), "ratio_ci95": interval,
        "regression": interval[0] > maximum_ratio,
        "main_median_ns": statistics.median(a for a, _ in samples),
        "current_median_ns": statistics.median(b for _, b in samples),
        "samples": samples,
    }


def compiler_environment(compiler, cache):
    """Isolate runtime caches and use the bridge archives belonging to each compiler."""
    env = os.environ.copy()
    env["ELEPHC_RUNTIME_CACHE_DIR"] = str(cache)
    libraries = compiler.parent
    if (libraries / "libelephc_magician.a").exists():
        catalog = Path("src/linker/bridges.rs").read_text()
        for variable in re.findall(r'env_var: "(ELEPHC_[A-Z_]+)"', catalog):
            env[variable] = str(libraries)
    return env


def digest_file(path):
    """Hash large compiler archives without holding their contents in memory."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def run_program(binary, iterations):
    """Keep PHP argv inputs identical and reject failed or malformed timing runs."""
    result = subprocess.run([PROGRAM_ARGV0, str(iterations)], executable=str(binary), capture_output=True,
                            text=True, timeout=60, check=True)
    lines = result.stdout.splitlines()
    if len(lines) != 2 or not lines[0].isdigit() or int(lines[0]) <= 0:
        raise ValueError(f"invalid timing output from {binary}: {result.stdout!r}")
    return int(lines[0]), lines[1]


def measure_case(binaries, initial, samples, target_ns):
    """Calibrate once, check checksums, warm both programs, then alternate execution order."""
    reference = binaries.get("main", binaries["current"])
    elapsed, _ = run_program(reference, initial)
    maximum_iterations = 50000000
    iterations = min(maximum_iterations, max(1, int(initial * target_ns / elapsed)))
    elapsed, expected = run_program(reference, iterations)
    # Lazy eval initialization can dominate the first estimate. Recheck the actual duration.
    for _ in range(3):
        if elapsed >= target_ns * 0.8 or iterations == maximum_iterations:
            break
        iterations = min(maximum_iterations, max(iterations + 1, int(iterations * target_ns / elapsed)))
        elapsed, expected = run_program(reference, iterations)
    for binary in binaries.values():
        for _ in range(2):
            if run_program(binary, iterations)[1] != expected:
                raise ValueError("main/current workload checksums differ during warmup")
    pairs = []
    current_times = []
    for trial in range(samples):
        order = list(binaries)
        if trial % 2:
            order.reverse()
        values = {}
        for side in order:
            elapsed, checksum = run_program(binaries[side], iterations)
            if checksum != expected:
                raise ValueError(f"workload checksum changed for {side}")
            values[side] = elapsed
        current_times.append(values["current"])
        if "main" in values:
            pairs.append([values["main"], values["current"]])
    return iterations, expected, pairs, current_times


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=Path("target/debug/elephc"))
    parser.add_argument("--baseline-compiler", type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/memoir-throughput.json"))
    parser.add_argument("--max-ratio", type=float, default=1.03)
    parser.add_argument("--samples", type=int, default=25)
    parser.add_argument("--target-ms", type=int, default=200)
    parser.add_argument("--case", dest="selected_cases", action="append", choices=INITIAL_ITERATIONS,
                        help="repeat to investigate selected workloads; CI defaults to every workload")
    args = parser.parse_args()
    if args.samples < 9 or args.target_ms < 20:
        parser.error("use at least nine samples and a target of at least 20 milliseconds")
    if not math.isfinite(args.max_ratio) or args.max_ratio < 1:
        parser.error("--max-ratio must be finite and at least one")
    compilers = {"current": args.compiler.resolve()}
    if args.baseline_compiler:
        compilers = {"main": args.baseline_compiler.resolve(), **compilers}
        if not (compilers["main"].parent / "libelephc_magician.a").exists():
            parser.error("baseline compiler needs its own Magician bridge archive beside it")
    report = {
        "host": platform.system(), "arch": platform.machine(), "samples": args.samples,
        "argv0": PROGRAM_ARGV0,
        "target_ms": args.target_ms,
        "max_ratio": args.max_ratio, "compilers": {
            side: {"path": str(path), "sha256": digest_file(path),
                   "bridge_archives": {
                       archive.name: {"sha256": digest_file(archive), "bytes": archive.stat().st_size}
                       for archive in sorted(path.parent.glob("libelephc_*.a"))
                   }}
            for side, path in compilers.items()
        }, "cases": {},
    }
    # Pin both programs to the same inherited CPU on Linux. Darwin has no sched affinity API.
    if hasattr(os, "sched_getaffinity"):
        cpu = min(os.sched_getaffinity(0))
        os.sched_setaffinity(0, {cpu})
        report["cpu"] = cpu
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="memoir-throughput-", dir="target") as directory:
        work = Path(directory).resolve()
        environments = {side: compiler_environment(path, work / (side + "-cache"))
                        for side, path in compilers.items()}
        try:
            for name, initial in INITIAL_ITERATIONS.items():
                if args.selected_cases and name not in args.selected_cases:
                    continue
                source = work / (name + ".php")
                source.write_bytes((FIXTURES / source.name).read_bytes())
                for mode in ("off", "on"):
                    report["active_case"] = f"{name}-{mode}"
                    binaries = {}
                    for side, compiler in compilers.items():
                        binary = work / f"{name}-{side}-{mode}"
                        result = subprocess.run([str(compiler), "build", str(source), "--ir-opt", mode,
                                                 "-o", str(binary)], env=environments[side],
                                                capture_output=True, text=True, timeout=240, check=True)
                        if "Compiling elephc-" in result.stderr:
                            raise ValueError("bridge auto-build invalidates the performance comparison")
                        binaries[side] = binary
                    iterations, checksum, pairs, times = measure_case(
                        binaries, initial, args.samples, args.target_ms * 1000000)
                    record = {"iterations": iterations, "checksum": checksum,
                              "fixture_sha256": digest_file(source), "current_samples_ns": times,
                              "binary_sha256": {side: digest_file(binary)
                                                for side, binary in binaries.items()},
                              "binary_bytes": {side: binary.stat().st_size
                                               for side, binary in binaries.items()}}
                    if pairs:
                        record.update(paired_verdict(pairs, args.max_ratio))
                    report["cases"][f"{name}-{mode}"] = record
                    print(f"{name}-{mode}: ratio={record.get('ratio', 'baseline unavailable')}", flush=True)
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired, ValueError) as error:
            report["error"] = {"message": str(error), "stderr": str(getattr(error, "stderr", ""))[-20000:]}
            raise
        finally:
            args.output.write_text(json.dumps(report, indent=2) + "\n")
    if any(case.get("regression") for case in report["cases"].values()):
        raise SystemExit("Memoir throughput regression exceeds the paired confidence threshold")


if __name__ == "__main__":
    main()

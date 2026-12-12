#!/usr/bin/env python3
"""Run php-src PHPTs differentially against a local `php -n` and this worktree's elephc.

Same contract as run2.py, but self-contained: the elephc binary and the scratch work
tree are resolved from this file, so a copied worktree does not point at another
session's temporary directory.

usage: run3.py --corpus ROOT --out results.json [--jobs N] [--filter SUBSTR] DIR [DIR ...]
"""
import argparse
import concurrent.futures
import difflib
import json
import pathlib
import re
import os
import shutil
import stat
import subprocess
import time

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
ELEPHC = REPO / "target" / "debug" / "elephc"
WORK = HERE / "work3"

def force_rmtree(base):
    """Removes a fixture tree even where php-src tests left chmod-0000 directories."""
    force_chmod_tree(base)
    try:
        shutil.rmtree(base)
    except OSError:
        shutil.rmtree(base, ignore_errors=True)


def force_chmod_tree(base):
    """Makes a kept fixture tree walkable again for cargo's whole-package fingerprint scan."""
    stack = [base]
    while stack:
        directory = stack.pop()
        try:
            os.chmod(directory, stat.S_IRWXU)
        except OSError:
            pass
        try:
            entries = list(os.scandir(directory))
        except OSError:
            continue
        for entry in entries:
            try:
                is_dir = entry.is_dir()
            except OSError:
                continue
            if is_dir:
                stack.append(entry.path)
                continue
            try:
                os.chmod(entry.path, stat.S_IRUSR | stat.S_IWUSR)
            except OSError:
                pass
SECTION = re.compile(r"^--([A-Z_]+)--$", re.M)


def sections(text):
    out, marks = {}, list(SECTION.finditer(text))
    for i, m in enumerate(marks):
        end = marks[i + 1].start() if i + 1 < len(marks) else len(text)
        out[m.group(1)] = text[m.end():end].lstrip("\n")
    return out


def scrub(text, root):
    lines = []
    for line in text.splitlines():
        line = line.replace(str(root), "DIR")
        if " in " in line and ".php" in line:
            line = line.split(" in ")[0]
        lines.append(line.rstrip())
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(lines)


def ini_args(parts):
    args = []
    for line in parts.get("INI", "").splitlines():
        line = line.strip()
        if line and not line.startswith(";") and "=" in line:
            args += ["-d", line]
    return args


INCLUDE_LINE = re.compile(r"^(\s*(?:include|require)(?:_once)?\b)(.*)$", re.M)


def reduce_include_idiom(src):
    reduced = False
    if re.search(r"^\s*\$file_path\s*=\s*(__DIR__|dirname\(__FILE__\))\s*;", src, re.M):
        def fix(m):
            line = m.group(2)
            line = re.sub(r'"\$file_path/', '__DIR__ . "/', line)
            line = re.sub(r"\$file_path\s*\.", "__DIR__ .", line)
            return m.group(1) + line
        new = INCLUDE_LINE.sub(fix, src)
        reduced = new != src
        src = new
    new = re.sub(r'sprintf\("%s(/[^"]*)",\s*__DIR__\)', r'__DIR__ . "\1"', src)
    reduced = reduced or new != src
    return new, reduced


def run_one(corpus, path):
    name = str(path.relative_to(corpus))
    raw = path.read_text(errors="replace")
    parts = sections(raw)
    if "FILE" not in parts:
        return name, "SKIP", "no --FILE-- section"
    for unsupported in ("ARGS", "STDIN", "POST", "POST_RAW", "GET", "COOKIE", "CGI", "ENV",
                        "PHPDBG", "FILE_EXTERNAL", "REDIRECTTEST", "CAPTURE_STDIO"):
        if unsupported in parts:
            return name, "SKIP", f"needs --{unsupported}--"
    src, reduced = reduce_include_idiom(parts["FILE"])
    base = WORK / re.sub(r"[^A-Za-z0-9_]", "_", name)
    if base.exists():
        force_rmtree(base)
    try:
        php_dir, el_dir = base / "a", base / "b"
        for d in (php_dir, el_dir):
            d.mkdir(parents=True)
            (d / "p.php").write_text(src)
            for extra in path.parent.glob("*.inc"):
                shutil.copy(extra, d / extra.name)
            for extra in path.parent.iterdir():
                if extra.is_dir():
                    shutil.copytree(extra, d / extra.name, dirs_exist_ok=True)
                elif extra.is_file() and extra.suffix not in (".phpt", ".inc", ".php") and extra.stat().st_size < 1 << 20:
                    shutil.copy(extra, d / extra.name)
        ini = ini_args(parts)
        if "SKIPIF" in parts:
            (php_dir / "skip.php").write_text(parts["SKIPIF"])
            try:
                probe = subprocess.run(["php", "-n", *ini, "skip.php"], cwd=php_dir,
                                       capture_output=True, text=True, timeout=30)
                if probe.stdout.lower().lstrip().startswith("skip"):
                    return name, "SKIP", probe.stdout.strip()[:120]
            except subprocess.TimeoutExpired:
                return name, "SKIP", "SKIPIF timed out"
        try:
            php = subprocess.run(["php", "-n", *ini, "p.php"], cwd=php_dir,
                                 capture_output=True, text=True, timeout=30, errors="replace")
        except subprocess.TimeoutExpired:
            return name, "SKIP", "php timed out"
        try:
            build = subprocess.run([str(ELEPHC), "build", "p.php"], cwd=el_dir, capture_output=True,
                                   text=True, timeout=900, errors="replace")
        except subprocess.TimeoutExpired:
            return name, "BUILD", "elephc compile timed out"
        if build.returncode != 0:
            return name, "BUILD", (build.stdout + build.stderr).strip()[-600:]
        try:
            el = subprocess.run(["./p"], cwd=el_dir, capture_output=True, text=True, timeout=30,
                                errors="replace")
        except subprocess.TimeoutExpired:
            return name, "HANG", "elephc timed out"
        a = scrub(php.stdout + php.stderr, php_dir)
        b = scrub(el.stdout + el.stderr, el_dir)
        if a == b:
            shutil.rmtree(base, ignore_errors=True)
            detail = "reduced include idiom" if reduced else ""
            return name, "SAME", {"note": detail, "php_exit": php.returncode, "elephc_exit": el.returncode}
        diff = "\n".join(difflib.unified_diff(a.splitlines(), b.splitlines(), "php", "elephc",
                                              lineterm="", n=1))
        return name, ("INI" if ini else "DIFF"), {"diff": diff[:1500], "php_exit": php.returncode, "elephc_exit": el.returncode}
    finally:
        if base.exists():
            force_chmod_tree(base)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", required=True, type=pathlib.Path)
    ap.add_argument("--out", required=True, type=pathlib.Path)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--filter", default="")
    ap.add_argument("--elephc", type=pathlib.Path, default=None)
    ap.add_argument("dirs", nargs="+")
    args = ap.parse_args()
    global ELEPHC
    if args.elephc is not None:
        ELEPHC = args.elephc.resolve()
    WORK.mkdir(parents=True, exist_ok=True)
    tests = []
    for d in args.dirs:
        tests.extend(p for p in sorted((args.corpus / d).glob("*.phpt")) if args.filter in p.name)
    started = time.time()
    results = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = {pool.submit(run_one, args.corpus, t): t for t in tests}
        for fut in concurrent.futures.as_completed(futures):
            t = futures[fut]
            try:
                n, status, detail = fut.result()
            except Exception as exc:
                n, status, detail = str(t.relative_to(args.corpus)), "ERROR", repr(exc)[:300]
            results[n] = {"status": status, "detail": detail}
            print(f"{status:5} {n}", flush=True)
    tally = {}
    for n, r in results.items():
        d = n.rsplit("/", 1)[0]
        tally.setdefault(d, {}).setdefault(r["status"], 0)
        tally[d][r["status"]] += 1
    args.out.write_text(json.dumps({"elapsed_s": round(time.time() - started), "tally": tally,
                                    "results": results}, indent=1, sort_keys=True))
    for d, t in sorted(tally.items()):
        print(f"=== {d}: " + "  ".join(f"{k}={v}" for k, v in sorted(t.items()))
              + f"  total={sum(t.values())}")


if __name__ == "__main__":
    main()

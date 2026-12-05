#!/usr/bin/env python3
"""Exercise compiled ext/pgsql programs and pinned upstream cases on a disposable DB."""
import argparse
import base64
from collections import Counter
from contextlib import contextmanager, nullcontext
from difflib import unified_diff
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
CASES = ROOT / "tests/php_src/pgsql"
EXAMPLE = ROOT / "examples/pgsql"
UPSTREAM_CASES = CASES / "upstream_cases.json"


@contextmanager
def database():
    """Bind the test server to a random loopback port and remove its anonymous volume."""
    password = secrets.token_urlsafe(24)
    docker_env = dict(os.environ, POSTGRES_PASSWORD=password)
    container = subprocess.check_output(
        ["docker", "run", "--rm", "-d", "-p", "127.0.0.1::5432",
         "-e", "POSTGRES_DB=pgsql_test", "-e", "POSTGRES_PASSWORD", "postgres:16"],
        text=True, env=docker_env,
    ).strip()
    try:
        for _ in range(120):
            ready = subprocess.run(["docker", "exec", container, "pg_isready", "-q",
                                    "-h", "127.0.0.1", "-U", "postgres", "-d", "pgsql_test"])
            if ready.returncode == 0:
                break
            time.sleep(0.5)
        else:
            raise RuntimeError("Disposable PostgreSQL service did not become ready")
        port = subprocess.check_output(["docker", "port", container, "5432/tcp"], text=True)
        port = int(port.strip().split(":")[-1])
        yield f"host=127.0.0.1 port={port} user=postgres dbname=pgsql_test password={password}"
    finally:
        subprocess.run(["docker", "rm", "-f", "-v", container], check=True, stdout=subprocess.DEVNULL)


def upstream_cases() -> dict[str, str]:
    """Returns the pinned upstream fixture text, base64-encoded per file name."""
    return json.loads(UPSTREAM_CASES.read_text())


def inventory():
    """Verify the exact corpus and permit execution only for its functional entries."""
    entries = {}
    for line in (CASES / "inventory.tsv").read_text().splitlines()[2:]:
        name, oid, disposition = line.split("\t")
        if name in entries:
            raise ValueError(f"Duplicate inventory entry {name}")
        entries[name] = disposition
        if disposition == "functional":
            data = base64.b64decode(upstream_cases()[name])
            blob = b"blob " + str(len(data)).encode() + b"\0" + data
            if hashlib.sha1(blob).hexdigest() != oid:
                raise ValueError(f"Upstream blob mismatch in {name}")
    allowed = {name for name, reason in entries.items() if reason == "functional"}
    if len(entries) != 102 or allowed != set(upstream_cases()):
        raise ValueError("Pinned php-8.5.10 inventory differs from the checked-in corpus")
    return sorted(allowed)


def invoke(args, work, source, name, env, force=False, profile="8.5", settings=()):
    path = work / (name + ".php")
    if args.elephc:
        # A final closing tag has no output in these PHPT sections.
        source = re.sub(r"\?>[ \t]*\n?\Z", "", source)
        if args.upstream:
            source = source.replace("version_compare(", "pgsql_test_compare_versions(")
            source = source.replace("assert(", "pgsql_test_assert(")
    product = path.with_suffix("")
    # Both opaque eval fixtures load source from the environment at runtime.
    # Identical SKIPIF programs also share machine code but execute before every test.
    reusable = name == "opaque-eval" or name.startswith("skip-")
    reuse = bool(args.elephc and reusable and product.is_file())
    if not reuse:
        path.write_text(source)
    if args.elephc and not reuse:
        flags = ["--with-pgsql"] if force else []
        if name == "monitoring":
            flags.append("--with-monitoring")
        ini = [opt for row in settings for opt in ("--ini", row)]
        command = [str(args.elephc), "build", "--php-version", profile, *flags, *ini, str(path)]
        build = subprocess.run(command, capture_output=True, text=True, cwd=work, env=env, timeout=600 if name == "opaque-eval" else 240)
        if build.returncode:
            raise ValueError(build.stdout + build.stderr)
    if args.elephc:
        command = [str(product)]
    else:
        ini = [opt for row in settings for opt in ("-d", row)]
        command = [str(args.php), *ini, "-d", "display_errors=1", "-d", "log_errors=0",
                   "-d", "error_reporting=-1", "-d", "html_errors=0", str(path)]
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            text=True, errors="replace", timeout=90, cwd=work, env=env)
    if result.returncode:
        raise ValueError(f"Exit status {result.returncode}\n{result.stdout}")
    return result.stdout


def compare(actual, expected, formatted=False):
    actual, expected = actual.strip(), expected.strip()
    # The four EXPECTF placeholders used by this pinned corpus have PHP's
    # nonempty/empty and single-line/multiline distinctions.
    fields = {"%s": r"[^\n]+", "%d": r"[0-9]+", "%a": r".+", "%A": r".*"}
    if formatted:
        pattern = "".join(fields[s] if s in fields else re.escape(s)
                          for s in re.split(r"(%[sdaA])", expected))
        if re.fullmatch(pattern, actual, flags=re.DOTALL):
            return
    elif expected == actual:
        return
    diff = "\n".join(unified_diff(expected.splitlines(), actual.splitlines(),
                                  fromfile="expected", tofile="actual", lineterm=""))
    raise ValueError(diff)


def run_phpt(args, work, env, filename):
    source = base64.b64decode(upstream_cases()[filename]).decode("utf-8", "surrogateescape")
    parts = re.split(r"^--([A-Z]+)--\n", source, flags=re.M)
    sections = dict(zip(parts[1::2], parts[2::2]))
    if "SKIPIF" in sections:
        skip_source = sections["SKIPIF"]
        skip_name = "skip-" + hashlib.sha256(skip_source.encode()).hexdigest()[:16]
        skip = invoke(args, work, skip_source, skip_name, env)
        if skip.lower().strip().startswith("skip"):
            # A failed connection would otherwise mark nearly the entire suite skipped.
            allowed = {
                "10pg_convert.phpt": "skip libpq or backend >= 9.0",
                "12pg_insert.phpt": "skip libpq or backend >= 9.0",
                "13pg_select.phpt": "skip Server version ",
                "14pg_update.phpt": "skip libpq or backend >= 9.0",
                "pg_service.phpt": "skip pg_service unsupported",
            }
            if filename not in allowed or not skip.strip().startswith(allowed[filename]):
                raise ValueError("Unexpected SKIPIF reason: " + skip)
            return "SKIP", skip.strip()
        if skip.strip():
            raise ValueError("Unexpected SKIPIF output: " + skip)
    problems = []
    try:
        actual = invoke(args, work, sections["FILE"], Path(filename).stem, env)
        formatted = "EXPECTF" in sections
        compare(actual, sections["EXPECTF" if formatted else "EXPECT"], formatted)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        problems.append(str(error))
    if "CLEAN" in sections:
        try:
            clean = invoke(args, work, sections["CLEAN"], "clean", env)
            if clean.strip():
                raise ValueError(clean)
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            problems.append("CLEAN failed: " + str(error))
    if problems:
        raise ValueError("\n".join(problems))
    return "PASS", ""


def run_fixture(args, work, env, name):
    fixtures = CASES / "fixtures"
    eval_sources = {"eval": "roundtrip", "eval_reflection": "reflection", "eval_handles": "handles",
                    "eval_invalid_operations": "invalid_operations"}
    base = eval_sources.get(name, name)
    expected = (fixtures / (base + ".out")).read_text()
    source = (fixtures / (base + ".php")).read_text()
    if name in eval_sources:
        env = dict(env, ELEPHC_PGSQL_EVAL_SOURCE=source.removeprefix("<?php"))
        source = (fixtures / "eval.php").read_text()
    elif args.elephc and name == "reflection":
        # AOT resolves literal ReflectionFunction constructors. Each oracle name
        # becomes a constructor, while get_extension_funcs() independently checks enumeration.
        calls = [f"describe_pg_function(new ReflectionFunction('{fn}'));"
                 for fn in re.findall(r"^(pg_\w+) pgsql\(", expected, re.M)]
        marker = "foreach ($functions as $name) {\n    describe_pg_function(new ReflectionFunction($name));\n}"
        if len(calls) != 123 or marker not in source:
            raise ValueError("Reflection fixture disagrees with the pinned PHP 8.5.10 snapshot")
        source = source.replace(marker, "\n".join(calls))
    settings = {
        "pool_limits": ("pgsql.max_links=2", "pgsql.max_persistent=1", "pgsql.auto_reset_persistent=2"),
        "pool_disabled": ("pgsql.allow_persistent=off",),
    }.get(name, ())
    profile = "8.0" if name == "legacy" else "8.5"
    executable_name = "opaque-eval" if name in eval_sources else name
    compare(invoke(args, work, source, executable_name, env, force=name in eval_sources,
                   profile=profile, settings=settings), expected)
    if name == "monitoring" and args.elephc:
        check_monitoring(args, work, env)
    return "PASS", ""


def check_monitoring(args, work, env):
    """Check SQL attribution and measured database wait in a real capture."""
    capture = work / "pgsql-capture.json"
    subprocess.run([str(args.elephc), "monitor", "./monitoring", "--save", str(capture)],
                   check=True, timeout=90, cwd=work, env=env, capture_output=True)
    profile = json.loads(capture.read_text())
    node = next((row for row in profile["nodes"] if row["name"] == "pg_query_params"), {})
    sql = "SELECT $?::text AS monitored_value"
    if (node.get("io_exclusive") != 1 or node.get("wait_exclusive", 0) <= 0
            or node.get("network_exclusive") != 0 or profile["queries"] != [[sql, 1]]
            or not any(row["function"] == "pg_query_params" and row["executions"] == 1
                       for row in profile["query_callers"].get(sql, []))):
        raise ValueError("Expected one timed database operation attributed to pg_query_params")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    command = parser.add_mutually_exclusive_group()
    command.add_argument("--elephc", type=Path, help="Compiler for application programs")
    command.add_argument("--php", type=Path, help="PHP CLI with ext/pgsql loaded")
    parser.add_argument("--upstream", action="store_true", help="Run the inventory's functional upstream cases")
    parser.add_argument("--check-inventory", action="store_true", help="Verify provenance and exit")
    parser.add_argument("--case", action="append", help="Run only these exact names")
    parser.add_argument("--ci-service", action="store_true",
                        help="Use CI's existing disposable TLS service for the project fixtures")
    args = parser.parse_args()
    upstream = inventory()
    if args.check_inventory:
        print(f"{len(upstream)} functional upstream cases of 102 inventoried")
        return 0
    if args.ci_service and (args.upstream or os.getenv("GITHUB_ACTIONS") != "true"):
        parser.error("--ci-service is for local fixtures in the CI service job")
    if args.php:
        args.php = args.php.resolve()
    else:
        args.elephc = (args.elephc or ROOT / "target/debug/elephc").resolve()
    names = upstream if args.upstream else ["roundtrip", "connection_state", "eval", "mixed_hydration", "async", "transfers", "persistence", "weak_cache", "pool_limits", "pool_disabled", "relational", "monitoring", "readonly", "handles", "eval_handles", "reflection", "eval_reflection"]
    if not args.upstream and args.elephc:
        names.extend(("invalid_operations", "eval_invalid_operations"))
    if not args.upstream and (args.elephc or (args.case and "legacy" in args.case)):
        names.append("legacy")
    if args.case:
        if missing := set(args.case) - set(names):
            parser.error(f"Unknown cases: {sorted(missing)}")
        names = args.case
    service = nullcontext(os.environ["ELEPHC_PGSQL_CONNINFO"]) if args.ci_service else database()
    counts = Counter()
    with service as conninfo, tempfile.TemporaryDirectory(prefix="elephc-pgsql-") as tmp:
        work = Path(tmp)
        env = dict(os.environ, PGSQL_TEST_CONNSTR=conninfo, ELEPHC_PGSQL_CONNINFO=conninfo)
        # The upstream version fixture prints $_ENV, including credentials under
        # some PHP configurations. Keep it out of all diagnostics.
        for file in ("elephc.toml", "elephc.lock"):
            shutil.copy(EXAMPLE / file, work / file)
        if args.elephc:
            subprocess.run([str(args.elephc), "native", "install", "--locked",
                            "--manifest-path", str(work / "elephc.toml")], check=True, env=env)
        if args.upstream:
            shutil.copytree(CASES / "upstream/inc", work / "inc")
            shutil.copy(CASES / "upstream/php.gif", work)
            if args.elephc:
                # Elephc has no version_compare(). The pinned cluster and managed
                # client are newer than every upstream PostgreSQL version threshold.
                shutil.copy(CASES / "fixtures/phpt_support.inc", work / "inc")
                with (work / "inc/config.inc").open("a") as config:
                    config.write('\nrequire_once __DIR__ . "/phpt_support.inc";\n')
                helper = work / "inc/skipif.inc"
                helper.write_text(helper.read_text().replace("version_compare(", "pgsql_test_compare_versions("))
        for name in names:
            try:
                func = run_phpt if args.upstream else run_fixture
                status, reason = func(args, work, env, name)
            except (ValueError, OSError, subprocess.SubprocessError) as error:
                status = "FAIL"
                reason = ("Unexpected version or environment output" if name == "00version.phpt"
                          else str(error).replace(conninfo, "[test database]"))
            counts[status] += 1
            print(f"{status} {name} {reason}".rstrip(), flush=True)
    print(f"{counts['PASS']} passed, {counts['SKIP']} skipped, {counts['FAIL']} failed")
    return int(counts["FAIL"] != 0)


if __name__ == "__main__":
    sys.exit(main())

"""Reduce a PHP heap leak while requiring each candidate to agree with PHP."""
import argparse
from pathlib import Path
import subprocess
import tempfile


def reduce_lines(lines, fails):
    """Delete chunks until no single remaining line can be removed."""
    width = max(1, len(lines) // 2)
    while True:
        changed = False
        for start in range(1, len(lines), width):
            candidate = lines[:start] + lines[start + width:]
            if fails("".join(candidate)):
                lines = candidate
                changed = True
                break
        if changed:
            continue
        if width == 1:
            return "".join(lines)
        width = max(1, width // 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--compiler", default="target/debug/elephc")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir="target") as work:
        source = Path(work) / "case.php"
        binary = Path(work) / "case"

        def fails(text):
            """Require matching stdout and an actual native heap leak, excluding build failures."""
            source.write_text(text)
            try:
                oracle = subprocess.run(["php", source], capture_output=True, timeout=10)
                if oracle.returncode or oracle.stderr:
                    return False
                build = subprocess.run([args.compiler, "build", source, "--heap-debug", "-o", binary],
                                       capture_output=True, timeout=120)
                if build.returncode:
                    return False
                run = subprocess.run([binary], capture_output=True, timeout=10)
                return (run.returncode == 0 and run.stdout == oracle.stdout
                        and b"leak summary: live_blocks=" in run.stderr)
            except subprocess.TimeoutExpired:
                return False

        text = args.source.read_text()
        if not fails(text):
            parser.error("input does not reproduce a heap leak with PHP-equivalent stdout")
        args.output.write_text(reduce_lines(text.splitlines(keepends=True), fails))


if __name__ == "__main__":
    main()

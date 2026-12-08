#!/usr/bin/env python3
"""Regenerates src/scanner/stubs.txt, the runtime-stub manifest for `elephc scan`.

The manifest enumerates every surface member the compiler ships as a stub that
COMPILES but THROWS at run time, extracted from the same files that carry the
stubs (the preludes and bridge option handling), so the two can never drift
quietly: `cargo test --lib scanner::` re-derives the same extraction and fails
on any difference.

Sources (single truth each):
- src/image_prelude.rs: `e_str("Class::method() is not supported in elephc")`
- src/curl_prelude.rs: the `$option === <number>` arms guarded by the
  unsupported-warning call, names resolved through scripts/docs/curl_surface.json.
  The current prelude only has the generic `$applied === 0` branch, so this source
  derives no rows today; the extraction stays ready for the next per-option arm.
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "src" / "scanner" / "stubs.txt"

rows: set[tuple[str, str, str, str]] = set()

# Image prelude: every thrown-phrase string inside e_str("...")
image = (ROOT / "src" / "image_prelude.rs").read_text()
for match in re.finditer(r'e_str\("([^"]*)"\)', image):
    message = match.group(1)
    if "is not supported in elephc" not in message:
        continue
    m = re.match(r'([A-Za-z]+)::([A-Za-z0-9_]+)\(\)(.*)$', message)
    if m and ("is not supported in elephc" in m.group(3) or "requires" in m.group(3)):
        rows.add(("method", "image", f"{m.group(1)}::{m.group(2)}", message))
        continue
    c = re.match(r'([A-Za-z]+)(?: is| requires)', message)
    if c:
        rows.add(("class", "image", c.group(1), message))
        continue
    if message.strip().startswith("is not supported"):
        continue  # a dynamic message ($prefix . " is not supported…"): not a static stub
    print(f"unparsed image stub phrase: {message!r}", file=sys.stderr)
    sys.exit(1)

# Curl prelude: unsupported multi_setopt arms; names resolved from the frozen surface.
# The current prelude keeps only the generic `$applied === 0` branch, so this loop
# derives no rows. It remains here so the extractor and the Rust audit stay honest
# when a future per-option arm returns.
curl = (ROOT / "src" / "curl_prelude.rs").read_text()
surface = json.loads((ROOT / "scripts" / "docs" / "curl_surface.json").read_text())
by_value: dict[int, str] = {}
constants = surface.get("constants", {})
for name, kind in surface["option_kinds"].items():
    value = constants.get(name)
    if value is not None:
        by_value[int(value)] = name
for match in re.finditer(
        r"if \(\$option === (\d+)\) \{\s*\n\s*__elephc_curl_multi_setopt_unsupported_warning", curl):
    number = int(match.group(1))
    name = by_value.get(number)
    if not name:
        print(f"curl unsupported option {number} has no surface name", file=sys.stderr)
        sys.exit(1)
    rows.add(("const", "curl", name,
              f"{name} is not supported by this build "
              f"(curl_multi_setopt() answers false with an unsupported-option warning)"))

lines = [f"{kind}\t{surface}\t{identifier}\t{message}"
         for kind, surface, identifier, message in sorted(rows)]
OUT.write_text("\n".join(lines) + "\n")
print(f"{len(rows)} stubs -> {OUT.relative_to(ROOT)}")

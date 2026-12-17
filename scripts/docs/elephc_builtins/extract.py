"""Extract builtin metadata from Elephc's shared builtin contracts and bindings.

Every PHP builtin surface is declared once in ``elephc-builtin-contract``. The
compiler's ``builtin!`` files and Magician's ``eval_builtin!`` files join their
backend-specific behavior by stable contract ID and are collected through
`inventory`. The authoritative assembled data is therefore read from the registry
itself, via the ``gen_builtins`` example (``cargo run --example gen_builtins --
--include-internal``), NOT by regex-scraping ``catalog.rs`` / ``signatures.rs``
(which the migration emptied). The exporter also attaches, per builtin, the eval
interpreter's (elephc-magician) support block sourced from the ``eval_builtin!``
registry, plus records for builtins only the eval interpreter exposes.

For each builtin we enrich the registry data with:

1. its backend-neutral lowering boundary and typed EIR runtime target,
2. its documentation area from the registry's own ``Area`` metadata plus the
   smaller user-facing category overrides,
3. optional type-precision refinements for non-scalar params/returns that the
   registry represents coarsely as ``Mixed`` (``PARAM_TYPES`` / ``RETURN_TYPE_OVERRIDES``).

Language constructs, dedicated syntax, injected preludes, and eval-only surfaces
come from the same shared contract export as ordinary registry builtins. Their
compiler lowering route remains backend-specific metadata, but their signature is
never reconstructed in Python.

The output is a list of :class:`registry.Builtin` written to a JSON file in
``scripts/docs/builtin_registry.json``.
"""

from __future__ import annotations

import argparse
import ast
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Optional

# Make ``registry`` importable when running this file directly.
sys.path.insert(0, str(Path(__file__).resolve().parent))

from registry import (  # noqa: E402  (sys.path tweak above)
    AREA_BY_NAME,
    Builtin,
    BuiltinSig,
    DESCRIPTION_OVERRIDES,
    INTERNAL_NOTES,
    LoweringInfo,
    PARAM_TYPES,
    Parameter,
    RETURN_TYPE_OVERRIDES,
    REGISTRY_AREA_DEFAULTS,
    REGISTRY_AREA_OVERRIDES,
    RUNTIME_HELPER_OVERRIDES,
    slug,
)


# ---------------------------------------------------------------------------
# Registry source of truth: the `gen_builtins` binary
# ---------------------------------------------------------------------------

def run_gen_builtins(repo: Path) -> list[dict]:
    """Return the registry as a list of dicts by invoking the `gen_builtins` example.

    Includes `internal` builtins (the docs pipeline renders compiler-internals
    pages for the `__elephc_*` helpers) and per-builtin eval-interpreter support
    blocks. Prefers a prebuilt binary under ``target/{release,debug}/examples/``
    when present (fast path for CI, which builds it first); otherwise falls back
    to ``cargo run``.

    THE CANONICAL DOCUMENTATION CONFIGURATION IS ``--features curl`` (the root
    package's relay; see ``Cargo.toml``). The PHP-visible ``curl_*`` contracts live
    in ``elephc-builtin-contract``'s feature-gated ``catalog_curl`` module and
    Magician's matching ``eval_builtin!`` homes behind its own ``curl`` feature, so
    a default-feature exporter simply cannot see that surface — it would silently
    emit a catalog thirty-five functions short. The committed registry and pages are
    generated feature-on, and :func:`_require_canonical_configuration` below refuses
    to continue against a default-feature build rather than let a stale prebuilt
    binary regenerate a different, smaller catalog.
    """
    cmd = list(_gen_builtins_command(repo))
    proc = subprocess.run(cmd, cwd=repo, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.exit(
            "gen_builtins failed "
            "(build it with `cargo build --example gen_builtins --features curl`):\n"
            + proc.stderr
        )
    try:
        entries = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:  # pragma: no cover - defensive
        sys.exit(f"gen_builtins produced invalid JSON: {exc}")
    _require_canonical_configuration(entries)
    return entries


def _gen_builtins_command(repo: Path) -> list[str]:
    """Return the exporter command line (prebuilt binary if fresh, else ``cargo run``)."""
    if os.environ.get("ELEPHC_DOCS_PREBUILT") == "1":
        exe = repo / "target/debug/examples/gen_builtins"
        if not exe.is_file() or not os.access(exe, os.X_OK):
            raise RuntimeError("Restore the curl docs exporter artifact before generating documentation")
        return [str(exe), "--include-internal"]
    cmd: list[str]
    source_inputs = [repo / "Cargo.toml", repo / "Cargo.lock", repo / "tools" / "gen_builtins.rs"]
    source_inputs.extend((repo / "crates").rglob("Cargo.toml"))
    source_inputs.extend((repo / "crates").rglob("build.rs"))
    if (repo / "build.rs").exists():
        source_inputs.append(repo / "build.rs")
    source_inputs.extend((repo / "src").rglob("*.rs"))
    source_inputs.extend((repo / "crates" / "elephc-builtin-contract").rglob("*.rs"))
    source_inputs.extend((repo / "crates" / "elephc-magician" / "src").rglob("*.rs"))
    newest_source_mtime = max(path.stat().st_mtime for path in source_inputs if path.exists())
    # CI builds the debug exporter immediately before this script runs. Prefer it over a
    # release executable whose timestamp may have been refreshed by cache restoration.
    for profile in ("debug", "release"):
        exe = repo / "target" / profile / "examples" / "gen_builtins"
        if exe.exists() and exe.stat().st_mtime >= newest_source_mtime:
            cmd = [str(exe), "--include-internal"]
            break
    else:
        cmd = [
            "cargo", "run", "--quiet", "--features", "curl", "--example", "gen_builtins", "--",
            "--include-internal",
        ]
    return cmd


# Every feature-gated catalog slice the canonical documentation configuration must
# contain, as (label, matcher, expected count, cargo flag that publishes it). A
# feature-gated slice is the only way the exporter can come back SHORT without failing
# outright, so each one is pinned here.
_REQUIRED_SURFACES = (
    (
        "PHP-visible curl_*",
        lambda entry: entry["name"].startswith("curl_"),
        35,
        "--features curl",
    ),
)


def _require_canonical_configuration(entries: list[dict]) -> None:
    """Fail unless the exporter was built in the canonical documentation configuration."""
    for label, matches, expected, flag in _REQUIRED_SURFACES:
        found = sum(1 for entry in entries if matches(entry))
        if found == expected:
            continue
        # Zero found is a wrong-configuration diagnosis; any other count means the
        # surface really did change size and the constant above needs bumping. Saying
        # "rebuild with the feature" for the second case sends the reader hunting a
        # stale binary that is not there.
        if found == 0:
            sys.exit(
                f"gen_builtins exported no {label} entries, expected {expected}.\n"
                "The committed docs are generated in ONE canonical configuration; rebuild\n"
                f"the exporter with `cargo build --example gen_builtins {flag}`\n"
                "(a stale default-feature binary under target/*/examples/ is the usual cause)."
            )
        sys.exit(
            f"gen_builtins exported {found} {label} entries, expected {expected}.\n"
            f"The {label} surface changed size. If that is intended, update the expected\n"
            "count in _REQUIRED_SURFACES (scripts/docs/elephc_builtins/extract.py) and\n"
            "regenerate; the constant exists so a shrinking catalog cannot pass silently."
        )


# ---------------------------------------------------------------------------
# Home-file map: name -> its single-source registry declaration
# ---------------------------------------------------------------------------

# Core registry-machinery files under src/builtins/ that are NOT builtin homes.
_NON_HOME_FILES = {
    "spec.rs",
    "registry.rs",
    "macros.rs",
    "convert.rs",
    "docs.rs",
    "mod.rs",
    "parity_tests.rs",
}

_CONTRACT_RE = re.compile(r'contract:\s*"([^"]+)"')
_CORE_HOME_RE = re.compile(r'core_builtin_home!\(\s*"([^"]+)"')


def build_home_file_map(repo: Path) -> dict[str, str]:
    """Map each registry builtin name to its single-source home file.

    Scans every builtin home file under ``src/builtins/`` (skipping the registry
    machinery files) and reads its ``builtin!`` shared-contract key. Backend
    lowering metadata comes from the exported semantic descriptor, never from
    a Rust emitter path.
    """
    out: dict[str, str] = {}
    builtins_root = repo / "src" / "builtins"
    for path in builtins_root.rglob("*.rs"):
        if path.name in _NON_HOME_FILES:
            continue
        text = path.read_text(encoding="utf-8")
        # A home file may declare one contract directly or a macro-generated family
        # (the sodium bindings keep 110 mechanically identical registrations in one
        # auditable table), so record every contract spelled in the file.
        contracts = [match.group(1).lower() for match in _CONTRACT_RE.finditer(text)]
        if not contracts:
            contracts = [match.group(1).lower() for match in _CORE_HOME_RE.finditer(text)]
        for canonical in contracts:
            out[canonical] = str(path.relative_to(repo))
    return out


# ---------------------------------------------------------------------------
# Emitter resolution: find the emitter fn definition, its doc + runtime helpers
# ---------------------------------------------------------------------------

DOC_COMMENT_RE = re.compile(r"^///\s?(.*)$")


def find_lowering_function_def(src: str, fn_name: str) -> Optional[tuple[str, int]]:
    """Find the (line_text, line_number) of ``fn <fn_name>(`` in ``src``."""
    lines = src.splitlines()
    for i, line in enumerate(lines, start=1):
        if re.match(rf"\s*(pub(?:\([^)]*\))?\s+)?fn\s+{re.escape(fn_name)}\s*\(", line):
            return (line, i)
    return None


def _leading_doc_comment(src: str, line: int) -> str:
    """Return the ``///`` doc-comment block immediately above the function at ``line``."""
    lines = src.splitlines()
    i = line - 2  # 1-based → index above the def
    out: list[str] = []
    while i >= 0 and lines[i].lstrip().startswith("///"):
        m = DOC_COMMENT_RE.match(lines[i].lstrip())
        if m:
            out.append(m.group(1).strip())
        i -= 1
    out.reverse()
    return "\n".join(out)


def collect_runtime_helpers(notes: str, body: str) -> list[str]:
    """Return the sorted set of ``__rt_*`` symbols mentioned in the doc + lowering body."""
    found = set(re.findall(r"\b__rt_[A-Za-z0-9_]+", notes)) | set(
        re.findall(r"\b__rt_[A-Za-z0-9_]+", body)
    )
    return sorted(found)


def resolve_lowering(
    repo: Path,
    read,
    dispatch: Path,
    lowering_dir: Path,
    emitter_fn: str,
    sig_file: Optional[str],
) -> LoweringInfo:
    """Resolve an emitter function name to its definition, doc notes, and helpers.

    Searches ``builtins.rs`` (root dispatcher) and every per-area submodule for
    ``fn <emitter_fn>(``. Returns a populated :class:`LoweringInfo` (with
    ``codegen_file``/``codegen_function``/``notes``/``runtime_helpers``) when found, or
    a bare one carrying only ``sig_file`` when not.
    """
    lowering = LoweringInfo(sig_file=sig_file)
    if not emitter_fn:
        return lowering
    for candidate in [dispatch, *sorted(lowering_dir.rglob("*.rs"))]:
        src_text = read(candidate)
        defn = find_lowering_function_def(src_text, emitter_fn)
        if defn is None:
            continue
        _, def_line = defn
        doc = _leading_doc_comment(src_text, def_line)
        body = "\n".join(src_text.splitlines()[def_line - 1 : def_line + 30])
        helpers = collect_runtime_helpers(doc, body)
        notes = [line for line in doc.splitlines() if line.strip()]
        return LoweringInfo(
            sig_file=sig_file,
            codegen_file=str(candidate.relative_to(repo)),
            codegen_function=emitter_fn,
            runtime_helpers=helpers,
            notes=notes,
        )
    return lowering


def resolve_registry_lowering(repo: Path, read, entry: dict, sig_file: str) -> LoweringInfo:
    """Describe a registry builtin's backend-neutral EIR lowering boundary."""
    semantics = entry.get("semantics") or {}
    strategy = semantics.get("target_strategy", "unknown")
    lowering_kind = semantics.get("lowering") or {}
    boundary_file = repo / "src" / "builtins" / "semantics.rs"
    notes = [
        f"Uses the `{strategy}` strategy from the single-source builtin descriptor.",
    ]
    if lowering_kind.get("kind") == "runtime_call":
        target = lowering_kind.get("target", "unknown")
        notes.extend(
            [
                f"Emits the typed EIR target `runtime.{target}` through `BuiltinLoweringContext`.",
                "The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.",
            ]
        )
    else:
        notes.append(
            "Emits backend-neutral EIR primitives or a small EIR graph through `BuiltinLoweringContext`."
        )
    return LoweringInfo(
        sig_file=sig_file,
        codegen_file=str(boundary_file.relative_to(repo)),
        codegen_function="lower_registry_call",
        notes=notes,
    )


def resolve_registry_area(canonical: str, registry_area: str) -> tuple[str, str]:
    """Resolve the stable docs category from registry metadata and explicit PHP families."""
    if canonical in REGISTRY_AREA_OVERRIDES:
        return REGISTRY_AREA_OVERRIDES[canonical]
    if canonical in AREA_BY_NAME:
        return AREA_BY_NAME[canonical]
    try:
        return REGISTRY_AREA_DEFAULTS[registry_area]
    except KeyError as exc:
        raise ValueError(
            f"builtin {canonical!r} has undocumented registry area {registry_area!r}"
        ) from exc


# ---------------------------------------------------------------------------
# Type + default rendering (registry data → doc vocabulary)
# ---------------------------------------------------------------------------

def _normalize_type(reg_type: str) -> str:
    """Preserve shared PHP unions and nullable types, simplifying standalone arrays."""
    reg_type = reg_type.strip()
    if reg_type.startswith("array") and "|" not in reg_type:
        return "array"
    return reg_type


def _param_refine_type(entry) -> Optional[str]:
    """Extract the display type from a `PARAM_TYPES` entry (``str`` or ``(type, name)``)."""
    if entry is None:
        return None
    if isinstance(entry, str):
        return entry or None
    ty = entry[0]
    return ty or None


# Maps a Rust `PhpType::<Variant>` to the doc's display type.
_PHPTYPE_DISPLAY = {
    "Str": "string",
    "Int": "int",
    "Bool": "bool",
    "Float": "float",
    "Void": "void",
    "Null": "null",
    "Mixed": "mixed",
    "Never": "never",
    "Array": "array",
    "AssocArray": "array",
    "Union": "mixed",
    "Buffer": "buffer",
}


def _extract_fn_body(text: str, fn_name: str) -> str:
    """Return the brace-matched body of ``fn <fn_name>(`` in ``text`` (or '')."""
    for prefix in ("pub(crate) ", "pub(super) ", "pub ", ""):
        start = text.find(f"{prefix}fn {fn_name}(")
        if start >= 0:
            break
    else:
        return ""
    brace = text.find("{", start)
    if brace < 0:
        return ""
    depth = 0
    for i in range(brace, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[brace : i + 1]
    return ""


def parse_home_check_return(home_text: str, resolve_body) -> Optional[str]:
    """Recover a precise return type from a home file's ``check`` hook, or ``None``.

    The registry types non-scalar returns coarsely as ``Mixed`` (arrays are
    declared ``Mixed`` + a check hook that returns the precise type). We locate the
    hook's body — a local ``fn check`` or, when ``check:`` points to a distinctively
    named shared fn (e.g. ``support::check_declared_names``), that fn resolved via
    ``resolve_body`` — then scan its ``Ok(PhpType::<Variant>)`` returns. When they
    agree on a single non-``mixed`` display type (or an array type dominates), we
    return it; otherwise ``None``.
    """
    m = re.search(r"\bcheck:\s*([A-Za-z0-9_:]+)", home_text)
    if not m:
        return None
    target = m.group(1)
    fn_name = target.split("::")[-1]
    if "::" in target and fn_name != "check":
        body = resolve_body(fn_name) or _extract_fn_body(home_text, fn_name)
    else:
        body = _extract_fn_body(home_text, "check")
    if not body:
        return None
    variants = re.findall(r"Ok\(\s*PhpType::([A-Za-z0-9_]+)", body)
    displays = {_PHPTYPE_DISPLAY.get(v, "mixed") for v in variants}
    # Array-passthrough pattern: the hook validates the argument is an array and
    # returns it unchanged (`Ok(ty)`), so the literal PhpType is never written.
    if re.search(r"Ok\(\s*[a-z_]\w*\s*\)", body) and "PhpType::Array" in body:
        displays.add("array")
    non_mixed = displays - {"mixed"}
    if len(non_mixed) == 1:
        return next(iter(non_mixed))
    if "array" in non_mixed:
        return "array"
    return None


def _render_default(value, optional: bool) -> Optional[str]:
    """Render a registry default value as a PHP-literal display string.

    Required params (``optional`` false) have no default (``None``). Optional
    params render their default: ``null``, ``true``/``false``, integers/floats
    verbatim, strings single-quoted, the ``PHP_INT_MAX``/``PHP_INT_MIN``/``E_ALL`` sentinels
    as constants, class-constant descriptors as ``Class::NAME``, and the empty-array
    sentinel as ``[]``.
    """
    if not optional:
        return None
    if value is None:
        return "null"
    # bool must precede int: bool is a subclass of int in Python.
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return str(value)
    if isinstance(value, list):
        return "[]"
    if isinstance(value, dict) and value.get("kind") == "class_constant":
        class_name = value.get("class")
        constant_name = value.get("name")
        if isinstance(class_name, str) and isinstance(constant_name, str):
            return f"{class_name}::{constant_name}"
    if isinstance(value, dict):
        # `{"constant": NAME}` names a global constant; `{"expr": SRC}` is verbatim PHP.
        return value.get("constant") or value.get("expr") or str(value)
    if isinstance(value, str):
        if value in ("PHP_INT_MAX", "PHP_INT_MIN", "E_ALL"):
            return value
        if any(ord(char) < 32 or ord(char) == 127 for char in value):
            escapes = {"\\": "\\\\", '"': '\\"', "$": "\\$", "\r": "\\r", "\n": "\\n", "\t": "\\t"}
            content = "".join(
                escapes.get(char, f"\\x{ord(char):02X}" if ord(char) < 32 or ord(char) == 127 else char)
                for char in value
            )
            return f'"{content}"'
        return "'" + value.replace("\\", "\\\\").replace("'", "\\'") + "'"
    return str(value)


NON_REGISTRY_LOWERING_FUNCTIONS: dict[str, str] = {
    "empty": "lower_empty",
    "isset": "lower_isset",
    "unset": "lower_unset_builtin",
}


def validate_presentation_overrides(repo: Path, entries: list[dict]) -> None:
    """Reject dead, oversized, or duplicate Python presentation overrides."""
    by_name = {entry["name"].lower(): entry for entry in entries}
    tables = {
        "AREA_BY_NAME": AREA_BY_NAME,
        "REGISTRY_AREA_OVERRIDES": REGISTRY_AREA_OVERRIDES,
        "PARAM_TYPES": PARAM_TYPES,
        "RETURN_TYPE_OVERRIDES": RETURN_TYPE_OVERRIDES,
        "RUNTIME_HELPER_OVERRIDES": RUNTIME_HELPER_OVERRIDES,
        "DESCRIPTION_OVERRIDES": DESCRIPTION_OVERRIDES,
        "INTERNAL_NOTES": INTERNAL_NOTES,
    }
    errors: list[str] = []
    for table_name, table in tables.items():
        missing = sorted(set(table) - set(by_name))
        if missing:
            errors.append(f"{table_name} references unknown contracts: {', '.join(missing)}")

    for name, refinements in PARAM_TYPES.items():
        entry = by_name.get(name)
        if entry is None:
            continue
        signature = entry.get("aot") or entry
        param_count = len(signature.get("params") or [])
        if len(refinements) > param_count:
            errors.append(
                f"PARAM_TYPES[{name!r}] has {len(refinements)} entries for "
                f"{param_count} effective AOT parameters"
            )

    registry_file = repo / "scripts" / "docs" / "elephc_builtins" / "registry.py"
    tree = ast.parse(registry_file.read_text(encoding="utf-8"), filename=str(registry_file))
    checked_tables = set(tables)
    for node in tree.body:
        if not isinstance(node, (ast.Assign, ast.AnnAssign)):
            continue
        target = node.target if isinstance(node, ast.AnnAssign) else node.targets[0]
        if not isinstance(target, ast.Name) or target.id not in checked_tables:
            continue
        if not isinstance(node.value, ast.Dict):
            errors.append(f"{target.id} must remain a literal dictionary for auditing")
            continue
        keys = [
            key.value
            for key in node.value.keys
            if isinstance(key, ast.Constant) and isinstance(key.value, str)
        ]
        duplicates = sorted({key for key in keys if keys.count(key) > 1})
        if duplicates:
            errors.append(f"{target.id} repeats keys: {', '.join(duplicates)}")

    if errors:
        raise ValueError("invalid builtin documentation overrides:\n- " + "\n- ".join(errors))


# ---------------------------------------------------------------------------
# Orchestration
# ---------------------------------------------------------------------------

# The shared contracts that have no dedicated ``catalog_<name>.rs`` module live in one file
# per PHP extension under ``catalog_data/``, mounted by this aggregator. The tables below
# name the aggregator; ``contract_catalog_file`` narrows it to the file that declares a
# given contract, so a page links straight to the signature it documents.
CATALOG_DATA_MODULE = "crates/elephc-builtin-contract/src/catalog_data.rs"
CATALOG_DATA_DIR = "crates/elephc-builtin-contract/src/catalog_data"


def contract_catalog_file(repo: Path, read, sig_file: str, canonical: str) -> str:
    """Return the catalog file declaring ``canonical`` when ``sig_file`` is the aggregator.

    Any other ``sig_file`` is already a single file and is returned unchanged. Exactly one
    ``catalog_data/*.rs`` file must declare the contract: none means the name moved to a
    dedicated catalog module and the caller's table is stale, several would make the link
    ambiguous. Both raise instead of publishing a page that points at the wrong file.
    """
    if sig_file != CATALOG_DATA_MODULE:
        return sig_file
    needle = f'BuiltinId::from_canonical_name("{canonical}")'
    homes = [
        path for path in sorted((repo / CATALOG_DATA_DIR).glob("*.rs")) if needle in read(path)
    ]
    if len(homes) != 1:
        found = [str(path.relative_to(repo)) for path in homes]
        raise ValueError(
            f"expected exactly one {CATALOG_DATA_DIR}/*.rs file declaring {canonical!r}, "
            f"found {found}"
        )
    return str(homes[0].relative_to(repo))


# Which injected prelude declares a ``prelude``-routed contract, keyed by the contract's
# own area. Each value is (source file under src/, human name used in the page note,
# contract module the signature lives in). The contract crate keeps the curl surface in a
# feature-gated catalog module, so curl entries carry a different ``sig_file`` than the
# always-on surfaces.
#
# THERE IS NO DEFAULT ENTRY ON PURPOSE. An unmapped area used to fall through to
# hash_prelude.rs, and a missing declaration used to fall through to line 1, so a
# prelude-provided contract added in a third area would have shipped a page naming the
# wrong prelude and linking to an unrelated line — generated, committed, and plausible
# enough to survive review. Both now raise. When a new prelude family lands, add its area
# here; the prelude sources the compiler can inject are enumerated in
# ``src/builtins/parity_tests.rs``'s ``injected_prelude_programs``, and its
# ``prelude_contracts_match_their_injected_signatures`` proves each contract is declared
# by exactly one of them.
PRELUDE_SOURCES: dict[str, tuple[tuple[tuple[str, ...], ...], str]] = {
    "sysvmsg": (
        (("sysv_prelude/surface.php", "System V IPC"),),
        "crates/elephc-builtin-contract/src/catalog_sysv.rs",
    ),
    "sysvsem": (
        (("sysv_prelude/surface.php", "System V IPC"),),
        "crates/elephc-builtin-contract/src/catalog_sysv.rs",
    ),
    "sysvshm": (
        (("sysv_prelude/surface.php", "System V IPC"),),
        "crates/elephc-builtin-contract/src/catalog_sysv.rs",
    ),
    "tokenizer": (
        (("tokenizer_prelude.rs", "tokenizer"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "curl": (
        (("curl_prelude.rs", "curl"),),
        "crates/elephc-builtin-contract/src/catalog_curl.rs",
    ),
    # The ext/hash contracts the hash prelude provides, keyed by module (`PhpModule::Hash`)
    # ahead of their area: the file-reading ones are `Area::Io`, the rest `Area::String`.
    # Its functions are built in `hash_prelude/build/functions.rs`.
    "hash": (
        (("hash_prelude/build/functions.rs", "hash"),),
        "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
    ),
    # The hash_* contracts (`Area::String`), plus the string surfaces the backend-gap
    # prelude provides (`levenshtein`). One area, several unrelated preludes: the label is per
    # file precisely so the second one is not described as the first.
    "string": (
        (
            ("hash_prelude/build/functions.rs", "hash"),
            ("backend_gap_prelude.rs", "backend-gap"),
            ("parse_str_prelude.rs", "parse_str"),
            ("strtok_prelude.rs", "strtok"),
            ("hash_pbkdf2_prelude.rs", "hash_pbkdf2"),
            ("version_compare_prelude.rs", "version_compare"),
        ),
        "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
    ),
    # Prelude-provided contracts seeded from the built prelude declarations live under
    # catalog_data/ (resolved per contract by ``contract_catalog_file``); each area maps
    # to the prelude (or preludes) declaring it.
    # `array_first` / `array_last` / `array_find_key` / `array_change_key_case`, and the
    # user-comparator set family (`array_udiff_assoc` and its siblings).
    "array": (
        (
            ("array_edge_prelude.rs", "array-edge"),
            ("array_ucompare_prelude.rs", "array-ucompare"),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "image": (
        (("image_prelude.rs", "image"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # Two preludes serve this area. `error_handling_prelude.rs` holds PHP's error/exception
    # surface (`error_reporting`, the handler stacks, `trigger_error`), which used to sit
    # inline in `web_prelude/build.rs` and is NOT a `--web` surface: the same declarations are
    # injected pay-for-use into a plain CLI build. The label travels with the file so the page
    # for `set_error_handler()` does not call it "the web prelude" any more.
    "web": (
        (
            ("web_prelude/build.rs", "web"),
            ("error_handling_prelude.rs", "error-handling"),
            ("shared_ini_prelude.rs", "web"),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "pgsql": (
        tuple(
            (file, "pgsql")
            for file in (
                "pgsql_prelude/advanced_async.php", "pgsql_prelude/advanced_copy.php",
                "pgsql_prelude/advanced_lob.php", "pgsql_prelude/fetch_object.php",
                "pgsql_prelude/build.rs", "pgsql_prelude/relational.rs",
                "pgsql_prelude/relational_dml.rs", "pgsql_prelude/metadata.rs",
            )
        ),
        "crates/elephc-builtin-contract/src/catalog_pgsql.rs",
    ),
    "mysqli": (
        (
            ("mysqli_prelude/build/procedural.rs", "mysqli"),
            ("mysqli_prelude/build/exception.rs", "mysqli"),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "pdo": (
        (("pdo_prelude/build.rs", "PDO"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "date": (
        (("tz_prelude.rs", "tz"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "types": (
        (("var_export_prelude.rs", "var_export"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # `var_export` renders to OUTPUT or to a string, so its contract sits in `Area::Io` while the
    # prelude that provides it is the same one `types` names.
    # The fileinfo functions are declared in `catalog_surfaces.rs`, so their home names that
    # signature file as its optional third element.
    "io": (
        (
            (
                "fileinfo_prelude/build.rs",
                "fileinfo",
                "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
            ),
            (
                "var_export_prelude.rs",
                "var_export",
                "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
            ),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # `preg_grep` (`PhpModule::Pcre`), keyed by module ahead of its `system` area.
    # The PHP-visible by-reference sodium mutators are ordinary prelude functions so
    # both AOT and eval use the shared reference-call machinery.
    "sodium": (
        (("sodium_prelude/mutators.rs", "sodium"),),
        "crates/elephc-builtin-contract/src/catalog_sodium.rs",
    ),
    # The core password provider is declared by the core password prelude.
    "password": (
        (("password_prelude.rs", "password"),),
        "crates/elephc-builtin-contract/src/catalog_password.rs",
    ),
    # `preg_filter` is `PhpModule::Pcre` too: the module key wins over its `system` area, and the
    # function lives in `preg_array_prelude.rs` with its signature in `catalog_surfaces.rs`.
    "pcre": (
        (
            ("pcre_prelude.rs", "PCRE"),
            (
                "preg_array_prelude.rs",
                "preg-array",
                "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
            ),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "random": (
        (("random_prelude.rs", "random"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # `preg_filter` is declared in `catalog_surfaces.rs`, not in the area's `catalog_data.rs`, so
    # its home names its own signature file as an optional third element.
    "system": (
        (
            ("version_prelude.rs", "version"),
            ("parse_ini_prelude.rs", "parse_ini"),
            (
                "proc_prelude.rs",
                "proc",
                "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
            ),
            (
                "preg_array_prelude.rs",
                "preg-array",
                "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
            ),
        ),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # `get_class_vars()` is built per program from its own class declarations.
    "callables": (
        (
            ("preg_array_prelude.rs", "preg-array"),
            ("class_vars_prelude.rs", "class-vars"),
        ),
        "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
    ),
    "opcache": (
        (("opcache_prelude/build.rs", "OPcache"),),
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    # The Intl procedural surface is built from the `functions.rs` spec table and
    # injected as synthetic PHP functions; its contracts live in their own module.
    "intl": (
        (("intl/functions.rs", "Intl"),),
        "crates/elephc-builtin-contract/src/catalog_intl.rs",
    ),
    # The xml surface keeps its own catalog module; the built prelude splits the parser
    # (`xml_*`) and writer (`xmlwriter_*`) declarations across two generated files.
    "xml": (
        (
            ("xml_prelude/build/parser.rs", "xml"),
            ("xml_prelude/build/writer.rs", "xml"),
            ("simplexml_prelude/generated.rs", "xml"),
        ),
        "crates/elephc-builtin-contract/src/catalog_xml.rs",
    ),
    # The libxml error state lives in the DOM prelude's `Libxml` part; the contracts sit in the
    # xml catalog file but carry `PhpModule::Libxml`, which selects this entry.
    "libxml": (
        (("dom_html_prelude/libxml.rs", "libxml"),),
        "crates/elephc-builtin-contract/src/catalog_xml.rs",
    ),
    # The tidy surface is built AST; the extractor's builder pattern finds
    # `function("tidy_*")` in the generated functions module.
    "tidy": (
        (("tidy_prelude/build/functions.rs", "tidy"),),
        "crates/elephc-builtin-contract/src/catalog_tidy.rs",
    ),
    # The filter surface is built AST across the public/input/surface declaration modules.
    "filter": (
        (
            ("filter_prelude/public.rs", "filter"),
            ("filter_prelude/input.rs", "filter"),
            ("filter_prelude/surface.rs", "filter"),
        ),
        "crates/elephc-builtin-contract/src/catalog_filter.rs",
    ),
    # The deprecated procedural zip API is built AST over the ZipArchive prelude.
    "zip": (
        (("zip_prelude/build.rs", "zip"),),
        "crates/elephc-builtin-contract/src/catalog_zip.rs",
    ),
    # The ftp surface is built AST; the single-command functions and the transfer
    # functions live in two generated modules.
    "ftp": (
        (
            ("ftp_prelude/build/functions.rs", "ftp"),
            ("ftp_prelude/build/transfer_functions.rs", "ftp"),
        ),
        "crates/elephc-builtin-contract/src/catalog_ftp.rs",
    ),
    # The readline surface is built AST over the pure-Rust `elephc_readline` bridge.
    "readline": (
        (("readline_prelude/build/functions.rs", "readline"),),
        "crates/elephc-builtin-contract/src/catalog_readline.rs",
    ),
}

# PHP-visible functions whose injected prelude is not keyed by the contract ``Module`` or
# ``Area``. Both locale functions are `Area::String` (like the hash prelude) but live in
# their own synthetic-AST prelude, so a per-name override keeps the page link truthful.
PRELUDE_SOURCE_BY_NAME: dict[str, tuple[str | tuple[str, ...], str, str]] = {
    "ftok": (
        "sysv_prelude/surface.php",
        "System V IPC",
        "crates/elephc-builtin-contract/src/catalog_sysv.rs",
    ),
    # Version-prelude functions whose contract area belongs to another prelude:
    # `get_debug_type` is `Area::Types`, `socket_set_timeout` is `Area::Io`.
    "get_debug_type": (
        "version_prelude.rs",
        "version",
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "socket_set_timeout": (
        "version_prelude.rs",
        "version",
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "pack": (
        "pack_prelude.rs",
        "pack",
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "parse_str": (
        "parse_str_prelude.rs",
        "parse_str",
        "crates/elephc-builtin-contract/src/catalog_data.rs",
    ),
    "setlocale": (
        "locale_prelude.rs",
        "locale",
        "crates/elephc-builtin-contract/src/catalog_locale.rs",
    ),
    "nl_langinfo": (
        "locale_prelude.rs",
        "locale",
        "crates/elephc-builtin-contract/src/catalog_locale.rs",
    ),
    # `md5_file` and `sha1_file` are `Area::Io` (ext/standard) but are declared by the
    # hash prelude, next to the functions they share their file reading with.
    "md5_file": (
        "hash_prelude/build/functions.rs",
        "hash",
        "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
    ),
    "sha1_file": (
        "hash_prelude/build/functions.rs",
        "hash",
        "crates/elephc-builtin-contract/src/catalog_surfaces.rs",
    ),
}


def find_prelude_declaration(source: str, canonical: str):
    """Locate where an injected prelude declares ``canonical``, in either prelude form.

    A prelude declares a PHP function in ONE OF TWO WAYS, and the generated page has to
    link to whichever one this prelude actually uses:

    * BUILT IN RUST — ``function("hash_copy")`` opening a ``synthetic_class`` builder
      chain. This is every stdlib prelude now, and it is why matching only the PHP form
      silently produced a line-1 anchor for all four ``hash_*`` pages.
    * PHP SOURCE TEXT — ``function hash_copy(...)`` at the start of a line inside the
      prelude's embedded source. ``curl_prelude.rs`` is the last one shaped this way
      (see its injector for why, and the ROADMAP entry for the conversion).

    A prelude that builds a FAMILY from a table (``array_ucompare_prelude.rs``: one
    ``("array_diff_uassoc", ...)`` row per function, each fed to ``function(name)``) is
    anchored on the function's table row, the one line that names it.

    Both patterns reject a longer identifier ending in the name, so
    ``__elephc_curl_easy_body`` cannot answer for ``curl_easy_body``. Returns the match, or
    ``None`` when neither form declares it — which the caller turns into a loud failure
    rather than an anchor pointing at an unrelated place in the file.
    """
    built = re.search(
        rf"(?<![A-Za-z0-9_])function\(\s*\"{re.escape(canonical)}\"\s*\)", source
    )
    if built is not None:
        return built
    # Intl lists one `IntlFunction { name: "...", ... }` spec per procedural
    # function; the injector turns each spec into a synthetic PHP declaration.
    intl = re.search(
        rf"(?<![A-Za-z0-9_])IntlFunction\s*\{{\s*name:\s*\"{re.escape(canonical)}\"",
        source,
    )
    if intl is not None:
        return intl
    # A PHP-source prelude can also expose a libc function through an `extern` declaration.
    php = re.search(
        rf"^(?:extern\s+)?function\s+{re.escape(canonical)}\s*\(", source, re.MULTILINE
    )
    if php is not None:
        return php
    return re.search(rf"^\s*\(\s*\"{re.escape(canonical)}\"\s*,", source, re.MULTILINE)


def find_pgsql_builder(source: str, candidate: str, name: str):
    """Find the row that generates a wrapper shared by a family of PostgreSQL operations."""
    # build.rs and the relational builders pass full PHP names to constructors
    # or store them in tuples. metadata.rs also expands bare libpq operations.
    names = [name]
    if candidate.endswith("/metadata.rs"):
        names.append(name.removeprefix("pg_"))
    for spelling in map(re.escape, names):
        match = re.search(
            rf'^\s*(?:\(?|(?:query|fetch|dml|escape_wrapper)\()"{spelling}"(?:[,)]|$)',
            source, re.MULTILINE,
        )
        if match is not None:
            return match
    if candidate.endswith("/metadata.rs"):
        operation = re.escape(name.removeprefix("pg_"))
        return re.search(rf'for (?:op|\(op, [^)]*\)) in \[[^]]*?"{operation}"', source)
    return None


def resolve_non_registry_lowering(
    repo: Path,
    read,
    dispatch: Path,
    lowering_dir: Path,
    canonical: str,
    aot_support: dict,
    area: str,
    module: str | None = None,
    deprecated: str | None = None,
) -> LoweringInfo:
    """Describe a compiler route that intentionally has no ``builtin!`` home."""
    contract_file = "crates/elephc-builtin-contract/src/catalog_surfaces.rs"
    if aot_support.get("kind") == "none":
        # Unbound contracts may live outside the older exceptional-surface catalog.
        needle = re.compile(rf'"{re.escape(canonical)}"')
        contract_src = repo / "crates/elephc-builtin-contract/src"
        candidates = [*contract_src.glob("catalog*.rs"), *(repo / CATALOG_DATA_DIR).glob("*.rs")]
        homes = [path for path in sorted(candidates) if needle.search(read(path))]
        if len(homes) != 1:
            raise ValueError(f"expected one neutral source for {canonical}, found {homes}")
        contract_file = str(homes[0].relative_to(repo))
    emitter_fn = NON_REGISTRY_LOWERING_FUNCTIONS.get(canonical)
    if emitter_fn:
        lowering = resolve_lowering(repo, read, dispatch, lowering_dir, emitter_fn, None)
        lowering.sig_file = contract_file
        return lowering

    lowering = LoweringInfo(sig_file=contract_file)
    kind = aot_support.get("kind")
    if kind == "prelude":
        try:
            source_entry = PRELUDE_SOURCE_BY_NAME.get(canonical)
            if source_entry is None:
                homes, sig_file = PRELUDE_SOURCES[module if module in PRELUDE_SOURCES else area]
            else:
                # A per-name override carries one label for one file or a tuple of files.
                source, label, sig_file = source_entry
                files = (source,) if isinstance(source, str) else source
                homes = tuple((file, label) for file in files)
        except KeyError:
            raise ValueError(
                f"prelude-provided builtin {canonical!r} is in contract area {area!r}, which "
                f"PRELUDE_SOURCES does not map to a prelude. Add the area (see the constant's "
                f"comment) — falling back to another area's prelude would publish a page "
                f"pointing at the wrong file with the wrong prose."
            ) from None
        lowering.sig_file = contract_catalog_file(repo, read, sig_file, canonical)
        prelude, label, match = None, None, None
        codegen_function = canonical
        for candidate, candidate_label, *candidate_sig_file in homes:
            prelude = repo / "src" / candidate
            match = find_prelude_declaration(read(prelude), canonical)
            if match is None and module == "pgsql" and candidate.endswith(".rs"):
                match = find_pgsql_builder(read(prelude), candidate, canonical)
            if match is not None:
                label = candidate_label
                if candidate_sig_file:
                    lowering.sig_file = contract_catalog_file(
                        repo, read, candidate_sig_file[0], canonical
                    )
                break
        if match is None and module == "pgsql" and deprecated:
            # Legacy spellings clone the canonical declaration. The same contract
            # deprecation message selects the target in add_aliases().
            if re.fullmatch(r"use pg_\w+\(\) instead", deprecated):
                prelude = repo / "src/pgsql_prelude/build.rs"
                codegen_function = "add_aliases"
                label = "pgsql"
                match = re.search(r"^fn add_aliases\(", read(prelude), re.MULTILINE)
        if match is None:
            listed = "/".join(home[0] for home in homes)
            raise ValueError(
                f"prelude-provided builtin {canonical!r} is not declared by src/{listed}. "
                f"Its contract area {area!r} maps there, so either the contract's area or "
                f"PRELUDE_SOURCES is wrong; a fallback would ship a page linking to "
                f"a prelude that does not implement it."
            )
        lowering.codegen_file = str(prelude.relative_to(repo))
        lowering.codegen_function = codegen_function
        lowering.notes.append(f"Implemented by the compiler-injected {label} prelude.")
    elif kind == "name-resolver-rewrite":
        rewriter = repo / "src" / "name_resolver" / "expressions.rs"
        lowering.codegen_file = str(rewriter.relative_to(repo))
        lowering.codegen_function = "rewrite_date_procedural_call"
        lowering.notes.append(
            "Rewritten by the name resolver into a constructor or method call on the "
            "corresponding builtin class before type checking."
        )
    elif kind == "language-construct":
        lowering.notes.append("Lowered through the compiler's dedicated language-construct path.")
    elif kind == "dedicated-syntax":
        lowering.notes.append("Lowered through a dedicated AST/EIR syntax node.")
    return lowering


def build_registry(repo: Path) -> list[Builtin]:
    """Build the complete catalog from shared contracts and backend bindings."""
    src = repo / "src"
    dispatch = src / "codegen" / "lower_inst" / "builtins.rs"
    lowering_dir = src / "codegen" / "lower_inst" / "builtins"

    gen = run_gen_builtins(repo)
    validate_presentation_overrides(repo, gen)
    home_map = build_home_file_map(repo)

    file_cache: dict[Path, str] = {}

    def read(p: Path) -> str:
        if p not in file_cache:
            file_cache[p] = p.read_text(encoding="utf-8")
        return file_cache[p]

    builtins_root = src / "builtins"

    def resolve_check_body(fn_name: str) -> str:
        """Return the body of a shared check fn ``fn <fn_name>(`` defined under src/builtins/."""
        for path in sorted(builtins_root.rglob("*.rs")):
            text = read(path)
            if f"fn {fn_name}(" in text:
                body = _extract_fn_body(text, fn_name)
                if body:
                    return body
        return ""

    builtins: list[Builtin] = []

    # --- shared contracts (ordinary registry entries and non-registry routes) ---
    for entry in gen:
        name = entry["name"]
        canonical = name.lower()
        aot_support = entry.get("aot") or {"supported": not entry.get("eval_only")}
        is_internal = bool(entry.get("internal"))
        in_catalog = not is_internal

        refine = PARAM_TYPES.get(canonical)
        # A `runtime-arity-validation` shim accepts PHP's full call shape and reports the
        # argument count itself, and a `prelude-routed-parameters` builtin hands the calls
        # that pass its trailing parameters to a prelude helper, so the PHP-visible
        # contract is the signature to document for both. Any other divergence changes the
        # documented compiled surface and keeps using the AOT profile.
        documented_signature = (
            entry
            if aot_support.get("signature_override_reason")
            in ("runtime-arity-validation", "internal-overload", "prelude-routed-parameters")
            else aot_support
        )
        signature = documented_signature if aot_support.get("supported") else entry
        params: list[Parameter] = []
        for i, p in enumerate(signature.get("params", [])):
            php_type = _normalize_type(p["type"])
            if php_type == "mixed" and refine and i < len(refine):
                better = _param_refine_type(refine[i])
                if better:
                    php_type = better
            params.append(
                Parameter(
                    name=p["name"],
                    php_type=php_type,
                    by_ref=bool(p.get("by_ref")),
                    default=_render_default(p.get("default"), bool(p.get("optional"))),
                    optional=bool(p.get("optional")),
                )
            )

        home_rel = home_map.get(canonical)
        if aot_support.get("kind") == "registry" and home_rel is None:
            raise ValueError(f"registry builtin {canonical!r} has no single-source home file")

        return_type = _normalize_type(entry.get("returns", "mixed"))
        # The registry types non-scalar returns as `Mixed`; recover the precise
        # type from the home file's `check` hook when possible.
        if return_type == "mixed" and home_rel:
            precise = parse_home_check_return(read(repo / home_rel), resolve_check_body)
            if precise:
                return_type = precise
        if canonical in RETURN_TYPE_OVERRIDES:
            return_type = RETURN_TYPE_OVERRIDES[canonical]
        if home_rel is not None:
            lowering = resolve_registry_lowering(repo, read, entry, home_rel)
        else:
            lowering = resolve_non_registry_lowering(
                repo, read, dispatch, lowering_dir, canonical, aot_support, entry["area"], entry.get("module"), entry.get("deprecated")
            )
        if canonical in RUNTIME_HELPER_OVERRIDES:
            lowering.runtime_helpers = RUNTIME_HELPER_OVERRIDES[canonical]

        description = DESCRIPTION_OVERRIDES.get(canonical, "")
        if not description:
            description = entry.get("summary", "") or ""
        if not description and lowering.notes:
            description = lowering.notes[0]

        if is_internal and canonical in INTERNAL_NOTES:
            lowering.notes = INTERNAL_NOTES[canonical] + lowering.notes

        # PostgreSQL lives in the compiler's general I/O area and has a separate
        # database reference section, like mysqli and PDO.
        routing_area = "pgsql" if entry["module"] == "pgsql" else entry["area"]
        area = resolve_registry_area(canonical, routing_area)

        builtins.append(
            Builtin(
                name=name,
                canonical_name=canonical,
                in_catalog=in_catalog,
                is_internal=is_internal,
                area=area[0],
                sub_area=area[1],
                sig=BuiltinSig(
                    params=params,
                    variadic=signature.get("variadic"),
                    return_type=return_type,
                ),
                lowering=lowering,
                description=description,
                examples=list(entry.get("examples") or []),
                eval_support=entry.get("eval"),
                aot_support=aot_support,
                eval_only=not bool(aot_support.get("supported")) and bool((entry.get("eval") or {}).get("supported")),
                is_extension=bool(entry.get("extension")),
                semantics=entry.get("semantics"),
                module=entry["module"],
                since=entry.get("since"),
            )
        )

    # Deterministic order for reproducible JSON.
    builtins.sort(key=lambda b: b.canonical_name)
    return builtins


def run_gen_symbols(repo: Path) -> dict:
    """Return the shared class-like and constant catalogs via ``gen_builtins --symbols``."""
    cmd = list(_gen_builtins_command(repo))
    cmd[cmd.index("--include-internal")] = "--symbols"
    proc = subprocess.run(cmd, cwd=repo, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.exit("gen_builtins --symbols failed:\n" + proc.stderr)
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as exc:  # pragma: no cover - defensive
        sys.exit(f"gen_builtins --symbols produced invalid JSON: {exc}")


def main_with(repo_root: Path, out: Path) -> int:
    """Build the registries from ``repo_root``: the function registry to ``out`` and the
    class/constant symbol registry to ``symbol_registry.json`` beside it."""
    builtins = build_registry(repo_root)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps([_builtin_to_dict(b) for b in builtins], indent=2, sort_keys=True),
        encoding="utf-8",
    )
    print(f"Wrote {len(builtins)} builtins to {out}", file=sys.stderr)
    symbols = run_gen_symbols(repo_root)
    symbols_out = out.parent / "symbol_registry.json"
    symbols_out.write_text(json.dumps(symbols, indent=2, sort_keys=True), encoding="utf-8")
    print(
        f"Wrote {len(symbols['classes'])} classes and {len(symbols['constants'])} constants "
        f"to {symbols_out}",
        file=sys.stderr,
    )
    return 0


def main() -> int:
    """CLI entry point: parse the registry and write ``builtin_registry.json``."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args()
    repo = args.repo_root.resolve()
    out = (args.out or repo / "scripts" / "docs" / "builtin_registry.json").resolve()
    return main_with(repo, out)


def _builtin_to_dict(b: Builtin) -> dict:
    """Serialize a :class:`Builtin` to the JSON schema consumed by the renderer."""
    return {
        "name": b.name,
        "canonical_name": b.canonical_name,
        "slug": slug(b.name),
        "area": b.area,
        "sub_area": b.sub_area,
        "in_catalog": b.in_catalog,
        "is_internal": b.is_internal,
        "is_extension": b.is_extension,
        "module": b.module,
        "since": b.since,
        "description": b.description,
        "examples": b.examples,
        "sig": {
            "params": [
                {
                    "name": p.name,
                    "type": p.php_type,
                    "by_ref": p.by_ref,
                    "default": p.default,
                    "optional": p.optional,
                }
                for p in b.sig.params
            ],
            "variadic": b.sig.variadic,
            "return_type": b.sig.return_type,
        },
        "lowering": {
            "sig_file": b.lowering.sig_file,
            "sig_arm": b.lowering.sig_arm,
            "checker_file": b.lowering.checker_file,
            "codegen_file": b.lowering.codegen_file,
            "codegen_function": b.lowering.codegen_function,
            "runtime_helpers": b.lowering.runtime_helpers,
            "notes": b.lowering.notes,
        },
        "semantics": b.semantics,
        "aot": b.aot_support or {"supported": not b.eval_only, "kind": "unknown"},
        "eval": b.eval_support or {"supported": False, "kind": "none"},
        "eval_only": b.eval_only,
    }


if __name__ == "__main__":
    sys.exit(main())

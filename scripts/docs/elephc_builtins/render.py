"""Render the JSON registry into per-builtin Markdown pages.

We generate two trees:

- ``docs/php/builtins/<slug>.md`` - user-facing reference (what does this
  function do, what does it return, examples).
- ``docs/internals/builtins/<slug>.md`` - compiler-internals reference
  (which descriptor lowers it, which typed EIR target it emits, what the type
  checker says about its arity, and where backend dispatch begins).

The renderer is *additive* by default: if a hand-written page already
exists, it is left untouched. Use ``--force`` to overwrite.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

from registry import AREAS, slug  # noqa: E402


# Builtin pages carry no `sidebar.order`: a global index renumbered every later page
# whenever one builtin was added or removed. The site sorts pages without an order
# by id, which is the same name order the pages are generated in.
USER_FRONTMATTER_TEMPLATE = """---
title: "{name}()"
description: {short_description}
---"""

INTERNALS_TEMPLATE = """---
title: "{name}() - internals"
description: {short_description}
---

## `{name}()` - internals

## Where it lives

- **Signature**: [`{sig_file}`]({sig_url})
{lowering_declaration}
{codegen_notes}

## Semantic descriptor

{semantic_descriptor_section}

## EIR and runtime boundary

{runtime_helpers_section}

## Signature summary

```php
{signature}
```

## {checker_heading}

{checker_notes}

## Eval interpreter (magician)

{eval_section}

## Cross-references

{user_link}
{see_also_section}
"""


def _short_description(b: dict) -> str:
    """Compose a one-liner description when none was authored."""
    if b.get("description"):
        return b["description"]
    area = b["area"]
    name = b["name"]
    if name.startswith("__elephc_"):
        return f"Internal compiler helper: {name}."
    return f"{name}() - {area.lower()} builtin supported by Elephc."


def _internals_short_description(b: dict) -> str:
    """Compose a one-liner for the internals page frontmatter."""
    return (
        f"Compiler internals for {b['name']}(): lowering path, type checks, "
        "and runtime helpers."
    )


def _signature_line(b: dict) -> str:
    parts: list[str] = []
    for p in b["sig"]["params"]:
        prefix = "&" if p["by_ref"] else ""
        parameter = f"{p['type']} {prefix}${p['name']}".lstrip()
        if p.get("default") is not None:
            parameter += f" = {p['default']}"
        parts.append(parameter)
    params = ", ".join(parts)
    if b["sig"]["variadic"]:
        sep = ", " if parts else ""
        params = f"{params}{sep}...${b['sig']['variadic']}"
    declaration = f"function {b['name']}({params})"
    rtype = b["sig"]["return_type"]
    return f"{declaration}: {rtype}" if rtype else declaration


def _parameters_section(b: dict) -> str:
    if not b["sig"]["params"] and not b["sig"].get("variadic"):
        return "**Parameters**: none."
    lines = ["**Parameters**:"]
    for p in b["sig"]["params"]:
        line = f"- `${p['name']}`"
        if p["type"]:
            line += f" (`{p['type']}`)"
        if p["by_ref"]:
            line += ", passed by reference"
        if p.get("default") is not None:
            line += f", default `{p['default']}`"
        if p.get("optional"):
            line += ", optional"
        lines.append(line)
    v = b["sig"].get("variadic")
    if v:
        lines.append(f"- `...${v}` - variadic: collects excess arguments into `${v}`.")
    return "\n".join(lines)


def _return_section(b: dict) -> str:
    rtype = b["sig"]["return_type"]
    return f"**Returns**: `{rtype}`" if rtype else "**Return type**: undeclared."


def _examples_section(b: dict) -> str:
    if not b.get("examples"):
        return "_No examples yet. Check `examples/` and `showcases/` for usage patterns._"
    blocks = ["**Examples**:"]
    for ex in b["examples"]:
        blocks.append(ex)
    return "\n\n".join(blocks)


def _notes_section(b: dict) -> str:
    if not b.get("notes"):
        return ""
    lines = ["**Notes**:"]
    for n in b["notes"]:
        lines.append(f"- {n}")
    return "\n".join(lines)


def _see_also_section(b: dict, prefix: str = "See also") -> str:
    if not b.get("see_also"):
        return ""
    return f"**{prefix}**: " + ", ".join(f"`{n}`" for n in b["see_also"])


def _runtime_helpers_section(b: dict) -> str:
    """Describe the typed EIR target and any explicitly known concrete helpers."""
    semantics = b.get("semantics") or {}
    lowering = semantics.get("lowering") or {}
    helpers = b["lowering"].get("runtime_helpers", [])
    lines: list[str] = []
    if lowering.get("kind") == "runtime_call":
        target = lowering.get("target", "unknown")
        lines.extend(
            [
                f"- **Typed EIR target**: `runtime.{target}`",
                "- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.",
            ]
        )
    elif lowering.get("kind") == "eir":
        lines.append(
            "- **Typed EIR target**: descriptor-emitted EIR primitives or graph; no opaque builtin call remains."
        )
    elif not helpers:
        route = (b.get("aot") or {}).get("kind")
        if route == "prelude":
            lines.append("_Implemented by an injected elephc-PHP prelude._")
        elif route == "language-construct":
            lines.append("_Lowered by a dedicated compiler language-construct path._")
        elif route == "dedicated-syntax":
            lines.append("_Lowered through a dedicated AST/EIR syntax node._")
        elif route == "none":
            if (b.get("eval") or {}).get("supported"):
                lines.append("_No compiled lowering: this surface is intentionally eval-only._")
            else:
                lines.append("_No compiled lowering is available for this contract._")
        else:
            lines.append("_No registry-backed typed runtime target applies._")
    if helpers:
        lines.append("- **Concrete helpers referenced directly by this lowering**:")
    for h in helpers:
        lines.append(f"  - `{h}`")
    return "\n".join(lines)


def _semantic_descriptor_section(b: dict) -> str:
    """Render the backend-neutral registry fields shared by compiler consumers."""
    semantics = b.get("semantics")
    if not semantics:
        route = (b.get("aot") or {}).get("kind")
        descriptions = {
            "language-construct": "Shared contract with a dedicated compiler language-construct implementation.",
            "dedicated-syntax": "Shared contract lowered through dedicated compiler syntax.",
            "prelude": "Shared contract implemented by an injected elephc-PHP prelude.",
            "none": "Shared contract intentionally unsupported by the AOT backend.",
        }
        return descriptions.get(route, "Shared contract without a registry semantic descriptor.")
    validation = semantics.get("validation") or {}
    ownership = semantics.get("ownership") or {}
    callable_policy = semantics.get("callable") or {}
    effects = semantics.get("effects") or {}
    requirements = semantics.get("requirements") or {}
    target_support = semantics.get("target_support") or []
    effect_detail = effects.get("kind", "unknown")
    if effects.get("kind") == "static":
        effect_detail += f" ({len(effects.get('names') or [])} declared effects)"
    requirement_detail = requirements.get("kind", "unknown")
    if requirements.get("kind") == "static":
        requirement_detail += f" ({len(requirements.get('values') or [])} requirements)"
    lines = [
        f"- **Target strategy**: `{semantics.get('target_strategy', 'unknown')}`",
        f"- **Validation**: `{validation.get('kind', 'unknown')}`",
        f"- **Result type source**: `{semantics.get('result_type', 'unknown')}`",
        f"- **Result ownership**: `{ownership.get('kind', 'unknown')}`",
        f"- **Effects**: `{effect_detail}`",
        f"- **Requirements**: `{requirement_detail}`",
        f"- **Callable policy**: `{callable_policy.get('kind', 'unknown')}`",
        "- **Target support**: "
        + (", ".join(f"`{target}`" for target in target_support) or "_none declared_"),
    ]
    key_input = semantics.get("array_key_input")
    if key_input:
        argument = key_input["argument"] + 1
        detail = f"values of argument #{argument}" if key_input["kind"] == "values" else f"argument #{argument}"
        if key_input.get("nullable"):
            detail += " (null selects complete rows)"
        lines.append(f"- **Original array key input**: {detail}; validated before key conversion.")
    return "\n".join(lines)


def _github_url(repo_root: Path, file_path: str) -> str:
    """Build a GitHub permalink for a file (assuming `main` branch - adjust as needed)."""
    rel = file_path
    return f"https://github.com/illegalstudio/elephc/blob/main/{rel}"


def _backend_signature_call(name: str, support: dict) -> str:
    """Render one backend support block as a PHP-like call signature."""
    params: list[str] = []
    for param in support.get("params") or []:
        php_type = param.get("type") or "mixed"
        by_ref = "&" if param.get("by_ref") else ""
        rendered = f"{php_type} {by_ref}${param['name']}"
        if param.get("optional"):
            default = param.get("default")
            rendered += f" = {'null' if default is None else default}"
        params.append(rendered)
    if support.get("variadic"):
        params.append(f"mixed ...${support['variadic']}")
    return f"{name}({', '.join(params)})"


AVAILABLE = "Available"
NOT_AVAILABLE = "Not available yet"


def _availability_section(b: dict) -> str:
    """Support table for the two backends, plus the caveats a user must know.

    The table says only whether compiled code and Magician's eval() have the
    builtin; how each backend implements it (registry lowering, injected prelude,
    `eval_builtin!` declaration) belongs to the internals page linked below.
    """
    aot = b.get("aot") or {"supported": not b.get("eval_only"), "kind": "unknown"}
    ev = b.get("eval") or {}
    cells = [AVAILABLE if aot.get("supported") else NOT_AVAILABLE,
             AVAILABLE if ev.get("supported") else NOT_AVAILABLE]
    lines = [
        "## Availability",
        "",
        "| Compiled (AOT) | Magician (eval) |",
        "|---|---|",
        f"| {cells[0]} | {cells[1]} |",
    ]
    notes: list[str] = []
    if aot.get("supported"):
        if (b.get("semantics") or {}).get("target_support_kind") == "host_only":
            notes.append(
                "Compiled code can call it on the three executable/release hosts "
                "(macOS ARM64, Linux ARM64, and Linux x86_64); calls are refused at "
                "compile time for iOS library targets."
            )
        reason = aot.get("signature_override_reason")
        if reason == "runtime-arity-validation":
            notes.append(
                "Compiled code accepts any argument count and raises PHP's "
                "`ArgumentCountError` at run time, so the signature shown is the "
                "PHP-visible one."
            )
        elif reason == "internal-overload":
            notes.append(
                "The compiled wrapper selects the PostgreSQL overload from the supplied "
                "arguments. PHP marks an optional argument with no reflected default "
                "as `UNKNOWN`."
            )
        elif reason == "prelude-routed-parameters":
            documented = (b.get("sig") or {}).get("params", [])
            routed = [p["name"] for p in documented][len(aot.get("params", [])):]
            names = ", ".join(f"`${name}`" for name in routed)
            notes.append(
                f"A compiled call that passes {names} is served by an injected "
                "elephc-PHP helper instead of the native runtime routine. A callable "
                "string (`$f = \"" + b["name"] + "\"; $f(...)`) reaches the native routine, "
                f"which does not take {names}."
            )
        elif reason:
            notes.append(
                "Compiled code accepts the signature shown above; eval() accepts "
                f"the broader `{_backend_signature_call(b['name'], ev)}`."
                if ev.get("supported")
                else "Compiled code accepts the signature shown above."
            )
    if b.get("is_extension"):
        notes.append(
            "Hidden in PHP-only mode: this builtin is an elephc extension with no "
            "PHP equivalent, so programs compiled with "
            "[`--php-only`](../../../compiling/cli-reference.md#php-only-mode) "
            "treat the name as nonexistent, in compiled code and inside eval'd code."
        )
    if notes:
        lines.append("")
        lines += [f"- {note}" for note in notes]
    return "\n".join(lines)


def _eval_internals_section(b: dict) -> str:
    """How the eval interpreter reaches this builtin, for the internals page."""
    ev = b.get("eval") or {}
    if ev.get("kind") == "opcache-dispatch":
        home = ev.get("home_file") or ""
        return (
            "Calls prefer the program's native OPcache prelude declarations, which "
            "carry the configured directives, live cache, and API restrictions. "
            "Dedicated interpreter handlers cover programs without those declarations "
            f"([`{home}`](https://github.com/illegalstudio/elephc/blob/main/{home})). "
            "This route does not use an `eval_builtin!` binding."
        )
    if not ev.get("supported"):
        return (
            "_Not callable from eval'd code - the magician interpreter has no "
            "entry for this builtin._"
        )
    if ev.get("kind") == "native-prelude":
        home = ev.get("home_file") or ""
        return (
            "Eval resolves the same native prelude declaration the AOT program calls "
            f"([`{home}`](https://github.com/illegalstudio/elephc/blob/main/{home})); "
            "there is no separate `eval_builtin!` binding, so named and dynamic calls "
            "share the compiled by-reference call machinery."
        )
    if ev.get("kind") == "runtime-bridge":
        home = ev.get("home_file") or ""
        return (
            "Eval runs the same compiled runtime routine as AOT code. The eval host "
            "registers the builtin's callable wrapper in the native-function catalog "
            f"([`{home}`](https://github.com/illegalstudio/elephc/blob/main/{home})); "
            "there is no `eval_builtin!` binding, and the parameters eval binds are "
            "those of the builtin's callable form."
        )
    if ev.get("kind") == "date-alias":
        home = ev.get("home_file") or ""
        return (
            "Dispatched as a procedural date/time alias by "
            f"[`{home}`](https://github.com/illegalstudio/elephc/blob/main/{home})."
        )
    home = ev.get("home_file") or ""
    hooks = ev.get("hooks") or []
    lines = [
        f"- **Declaration**: [`{home}`](https://github.com/illegalstudio/elephc/blob/main/{home}) (`eval_builtin!`)",
    ]
    execution = ev.get("execution")
    runtime_builtin_id = ev.get("runtime_builtin_id")
    if execution == "shared-runtime":
        lines.append(
            f"- **Execution**: shared generated-runtime ABI (`RuntimeBuiltinId({runtime_builtin_id})`)."
        )
    elif execution == "hybrid-adapter":
        lines.append(
            f"- **Execution**: generated-runtime ABI (`RuntimeBuiltinId({runtime_builtin_id})`) with a Magician fallback adapter."
        )
    elif execution == "interpreter-adapter":
        lines.append("- **Execution**: Magician interpreter adapter.")
    if ev.get("adapter_reason"):
        lines.append(f"- **Adapter reason**: `{ev['adapter_reason']}`.")
    if ev.get("signature_override_reason"):
        lines.append(
            f"- **Eval signature compatibility**: `{ev['signature_override_reason']}`."
        )
    lines.append(
        "- **Dispatch hooks**: "
        + (", ".join(f"`{h}`" for h in hooks) or "_none_ (shared runtime dispatch)"),
    )
    by_ref = [p["name"] for p in (ev.get("params") or []) if p.get("by_ref")]
    if by_ref:
        lines.append(
            "- **By-reference parameters**: "
            + ", ".join(f"`${n}`" for n in by_ref)
            + "."
        )
    if ev.get("variadic"):
        lines.append(f"- **Variadic**: collects excess arguments into `${ev['variadic']}`.")
    return "\n".join(lines)


def _internals_link(b: dict) -> str:
    """Cross-link to the internals page for this builtin.

    Internals pages are emitted for every catalog builtin - including
    constructs with no AOT lowering (aot kind none / language-construct /
    dedicated-syntax) - so the link always resolves. It is built relative to
    the current user-page path (docs/php/builtins/<area>/<name>.md) → the
    internals page lives at docs/internals/builtins/<area>/<name>.md.
    """
    name = b["name"]
    # From docs/php/builtins/<area>/<name>.md → docs/internals/builtins/<area>/<name>.md
    # requires three .. to climb out of php/builtins/<area>/, then descend.
    area = b["area"]
    target = f"../../../internals/builtins/{area.lower()}/{slug(name)}.md"
    if name.startswith("__elephc_"):
        target = f"../../../internals/builtins/_internal/{slug(name)}.md"
    return (
        f"## Internals\n\n"
        f"For how `{name}` is implemented in the compiler, see "
        f"[the internals page]({target})."
    )


def _join_sections(*sections: str) -> str:
    """Join non-empty page sections with one canonical blank line."""
    return "\n\n".join(section.strip() for section in sections if section.strip()) + "\n"


def render_user(b: dict, repo_root: Path) -> str:
    _ = repo_root  # reserved for future cross-repo links
    area_lower = b['area'].lower()
    article = "an" if area_lower[0] in "aeiou" else "a"
    frontmatter = USER_FRONTMATTER_TEMPLATE.format(
        name=b["name"],
        short_description=json.dumps(_short_description(b), ensure_ascii=False),
    )
    description = b.get("description") or (
        f"`{b['name']}()` is {article} {area_lower} builtin supported by Elephc. "
        "Behavior matches the PHP manual unless noted below."
    )
    return _join_sections(
        frontmatter,
        f"## {b['name']}()",
        f"```php\n{_signature_line(b)}\n```",
        description,
        _parameters_section(b),
        _return_section(b),
        _availability_section(b),
        _examples_section(b),
        _notes_section(b),
        _see_also_section(b),
        _internals_link(b),
    )


def render_internals(b: dict, repo_root: Path) -> str:
    sig_file = b["lowering"].get("sig_file")
    if not sig_file and b.get("eval_only"):
        # Eval-only builtins have no static signature home; point at the
        # magician declaration instead.
        sig_file = (b.get("eval") or {}).get("home_file")
    sig_file = sig_file or "src/types/signatures.rs"
    codegen_file = b["lowering"].get("codegen_file")
    codegen_function = b["lowering"].get("codegen_function") or "(none, type-checker only)"
    notes = b["lowering"].get("notes") or []
    helpers = b["lowering"].get("runtime_helpers", [])

    sig_url = _github_url(repo_root, sig_file)
    codegen_url = _github_url(repo_root, codegen_file) if codegen_file else ""

    checker_clause = ""
    if codegen_file:
        checker_clause = f" (`{codegen_function}`)"

    if (b.get("aot") or {}).get("supported") is False:
        lowering_declaration = "- **Lowering**: unavailable for this backend.\n- **Function symbol**: none."
    else:
        lowering_declaration = (
            f"- **Lowering**: [`{codegen_file or '(not lowered)'}`]({codegen_url}){checker_clause}\n"
            f"- **Function symbol**: `{codegen_function}()`"
        )

    codegen_notes = ""
    if notes:
        codegen_notes = "\n\n### Lowering notes\n\n" + "\n".join(f"- {n}" for n in notes)

    see_also = b.get("see_also") or []
    see_also_section = ""
    if see_also:
        see_also_section = "\n" + "\n".join(f"- `{n}()`" for n in see_also)

    if b.get("is_internal"):
        user_link = "- _No user-facing reference - this is a compiler internal helper._"
    elif b["name"].startswith("__elephc_"):
        user_link = (
            f"- [User reference for `{b['name']}()`](../../../php/builtins/_internal/{slug(b['name'])}.md)"
        )
    else:
        user_link = (
            f"- [User reference for `{b['name']}()`](../../../php/builtins/{b['area'].lower()}/{slug(b['name'])}.md)"
        )
    return INTERNALS_TEMPLATE.format(
        name=b["name"],
        short_description=json.dumps(_internals_short_description(b), ensure_ascii=False),
        slug=slug(b["name"]),
        user_link=user_link,
        lowering_declaration=lowering_declaration,
        sig_file=sig_file,
        sig_url=sig_url,
        codegen_file=codegen_file or "(not lowered)",
        codegen_url=codegen_url,
        checker_clause=checker_clause,
        codegen_function=codegen_function,
        codegen_notes=codegen_notes,
        semantic_descriptor_section=_semantic_descriptor_section(b),
        runtime_helpers_section=_runtime_helpers_section(b),
        signature=_signature_line(b),
        checker_heading="What the type checker enforces" if (b.get("aot") or {}).get("supported", True) else "Signature constraints",
        checker_notes=_checker_notes(b),
        eval_section=_eval_internals_section(b),
        see_also_section=see_also_section,
    )


def _checker_notes(b: dict) -> str:
    """Best-effort notes about what the type checker enforces. Pulled from
    check_builtin() arms in src/types/checker/builtins/*.rs - for now we
    just embed the arity information we know."""
    params = b["sig"]["params"]
    required = sum(1 for p in params if not p.get("optional"))
    total = len(params)
    lines = []
    if total == 0:
        lines.append("- **Arity**: takes no arguments.")
    elif required == total:
        lines.append(f"- **Arity**: takes exactly {total} argument{'s' if total != 1 else ''}.")
    else:
        lines.append(
            f"- **Arity**: takes {required}–{total} arguments "
            f"({total - required} optional)."
        )
    by_ref = [p["name"] for p in params if p.get("by_ref")]
    if by_ref:
        lines.append(f"- **By-reference parameters**: {', '.join('`$' + n + '`' for n in by_ref)}.")
    if b["sig"]["variadic"]:
        lines.append(f"- **Variadic**: collects excess arguments into `${b['sig']['variadic']}`.")
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Area index page
# ---------------------------------------------------------------------------


def _index_table_rows(builtins: list[dict], link_prefix: str = ".") -> list[str]:
    """Build the Markdown table rows used by area and master indexes.

    ``link_prefix`` is the path from the containing index page to the
    ``builtins/`` directory. For an area index at ``docs/php/builtins/<area>.md``
    it is ``"."``; for the master index at ``docs/php/builtins.md`` it is
    ``"./builtins"``.
    """
    rows: list[str] = []
    for b in builtins:
        sig = _signature_line(b).removeprefix(f"function {b['name']}")
        sig = " ".join(sig.split())
        rtype = b["sig"]["return_type"]
        return_cell = f"`{rtype}`" if rtype else "undeclared"
        area_folder = b["area"].lower()
        if b["name"].startswith("__elephc_"):
            link = f"{link_prefix}/_internal/{slug(b['name'])}.md"
        else:
            link = f"{link_prefix}/{area_folder}/{slug(b['name'])}.md"
        aot = "✓" if (b.get("aot") or {}).get("supported", not b.get("eval_only")) else "-"
        ev = "✓" if (b.get("eval") or {}).get("supported") else "-"
        rows.append(
            f"| [`{b['name']}()`]({link}) | `{sig}` | {return_cell} "
            f"| {aot} | {ev} |"
        )
    return rows


def render_area_index(area: str, builtins: list[dict], order: int = 0) -> str:
    """Render a per-area index page at docs/php/builtins/<area>.md."""
    relevant = [b for b in builtins if b["area"] == area and not b["is_internal"]]
    relevant.sort(key=lambda b: b["name"])
    lines = [
        "---",
        f'title: "{area} builtins"',
        f'description: "Builtins in the {area} category."',
        "sidebar:",
        f"  order: {order}",
        "---",
        "",
        f"## {area} builtins",
        "",
        "| Function | Signature | Returns | AOT | eval() |",
        "|---|---|---|:-:|:-:|",
    ]
    lines.extend(_index_table_rows(relevant))
    return "\n".join(lines) + "\n"


def render_master_index(builtins: list[dict]) -> str:
    """Render the master builtins index at docs/php/builtins.md."""
    relevant = [b for b in builtins if not b["is_internal"]]
    relevant.sort(key=lambda b: (b["area"], b["name"]))
    # Link the per-area index pages so they are reachable from the master index.
    areas = sorted({b["area"] for b in relevant})
    category_line = " · ".join(
        f"[{area}](./builtins/{area.lower()}.md)" for area in areas
    )
    lines = [
        "---",
        'title: "Builtins"',
        'description: "Index of all PHP builtins supported by Elephc."',
        "sidebar:",
        "  order: 0",
        "---",
        "",
        "## Builtins",
        "",
        f"Browse by category: {category_line}",
        "",
        "| Function | Signature | Returns | AOT | eval() |",
        "|---|---|---|:-:|:-:|",
    ]
    lines.extend(_index_table_rows(relevant, link_prefix="./builtins"))
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Entry point
# ---------------------------------------------------------------------------


def main_with(
    repo_root: Path,
    registry: Path,
    force: bool = False,
    user_dir: Path | None = None,
    internals_dir: Path | None = None,
) -> int:
    repo = repo_root.resolve()
    registry_path = registry.resolve()
    ud = (user_dir or (repo / "docs" / "php" / "builtins")).resolve()
    id_ = (internals_dir or (repo / "docs" / "internals" / "builtins")).resolve()
    return _do_render(repo, registry_path, ud, id_, force)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path(__file__).resolve().parents[3],
    )
    parser.add_argument(
        "--registry",
        type=Path,
        default=None,
    )
    parser.add_argument(
        "--out-user",
        type=Path,
        default=None,
        help="User-facing docs directory (default: <repo>/docs/php/builtins)",
    )
    parser.add_argument(
        "--out-internals",
        type=Path,
        default=None,
        help="Internals docs directory (default: <repo>/docs/internals/builtins)",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite existing hand-written pages",
    )
    args = parser.parse_args()

    repo = args.repo_root.resolve()
    registry_path = (
        args.registry or repo / "scripts" / "docs" / "builtin_registry.json"
    ).resolve()
    user_dir = (args.out_user or repo / "docs" / "php" / "builtins").resolve()
    internals_dir = (args.out_internals or repo / "docs" / "internals" / "builtins").resolve()
    return _do_render(repo, registry_path, user_dir, internals_dir, args.force)


def _clean_output_tree(root: Path) -> None:
    """Remove generated .md files and area subfolders so a --force render starts fresh.

    Removes every top-level Markdown file and generated area directory while leaving
    non-Markdown files untouched. This prevents stale area variants on case-insensitive
    filesystems before the canonical tree is recreated.
    """
    if not root.exists():
        return
    for entry in list(root.iterdir()):
        if entry.is_file() and entry.suffix == ".md":
            entry.unlink()
        elif entry.is_dir():
            # Remove the whole area subfolder; it will be recreated on demand.
            import shutil
            shutil.rmtree(entry, ignore_errors=True)


def _do_render(repo: Path, registry_path: Path, user_dir: Path, internals_dir: Path, force: bool) -> int:
    raw = json.loads(registry_path.read_text(encoding="utf-8"))
    # Split the catalog: user-facing pages skip compiler-internal helpers.
    catalog_builtins = [b for b in raw if b["in_catalog"]]
    internal_only = [b for b in raw if b["is_internal"] and not b["in_catalog"]]
    user_facing = [b for b in catalog_builtins if not b["is_internal"]]
    user_facing.sort(key=lambda b: (b["area"], b["name"]))
    catalog_builtins.sort(key=lambda b: (b["area"], b["name"]))
    internal_only.sort(key=lambda b: b["name"])

    if force:
        _clean_output_tree(user_dir)
        _clean_output_tree(internals_dir)

    user_dir.mkdir(parents=True, exist_ok=True)
    internals_dir.mkdir(parents=True, exist_ok=True)

    def area_dir(base: Path, b: dict) -> Path:
        """Resolve the per-area subfolder for a builtin (or _internal for compiler helpers)."""
        if b["name"].startswith("__elephc_"):
            return base / "_internal"
        return base / b["area"].lower()

    written = 0
    skipped = 0

    # Internals pages are emitted for every catalog builtin, including helpers.
    for b in catalog_builtins:
        i_dir = area_dir(internals_dir, b)
        i_dir.mkdir(parents=True, exist_ok=True)
        internals_path = i_dir / f"{slug(b['name'])}.md"
        if internals_path.exists() and not force:
            skipped += 1
        else:
            content = render_internals(b, repo).rstrip() + "\n"
            internals_path.write_text(content, encoding="utf-8")
            written += 1

    # Compiler-only builtin entries are tracked outside the PHP-visible catalog.
    for b in internal_only:
        i_dir = area_dir(internals_dir, b)
        i_dir.mkdir(parents=True, exist_ok=True)
        internals_path = i_dir / f"{slug(b['name'])}.md"
        if internals_path.exists() and not force:
            skipped += 1
        else:
            content = render_internals(b, repo).rstrip() + "\n"
            internals_path.write_text(content, encoding="utf-8")
            written += 1

    # User-facing pages are emitted only for non-internal builtins.
    for b in user_facing:
        u_dir = area_dir(user_dir, b)
        u_dir.mkdir(parents=True, exist_ok=True)
        user_path = u_dir / f"{slug(b['name'])}.md"
        if user_path.exists() and not force:
            skipped += 1
        else:
            user_path.write_text(render_user(b, repo), encoding="utf-8")
            written += 1

    # Master index: docs/php/builtins.md
    index_path = user_dir.parent / "builtins.md"
    if not index_path.exists() or force:
        index_path.write_text(
            render_master_index(user_facing),
            encoding="utf-8",
        )

    # The Astro site filters out README.md pages, so drop any legacy index.
    legacy_readme = user_dir / "README.md"
    if legacy_readme.exists():
        legacy_readme.unlink()

    # Per-area index pages: docs/php/builtins/<area>.md
    # (one top-level file per area, linking to <area>/<name>.md)
    for area_index, area in enumerate(AREAS, start=1):
        relevant = [b for b in user_facing if b["area"] == area]
        if not relevant:
            continue
        area_path = user_dir / f"{area.lower()}.md"
        if area_path.exists() and not force:
            continue
        area_path.write_text(
            render_area_index(area, user_facing, order=100 + area_index),
            encoding="utf-8",
        )

    print(
        f"Rendered: {written} pages ({skipped} kept hand-written). Master index at {index_path}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())

---
name: doc-update
description: Audit and update the docs/ wiki to match the current codebase. Checks every handwritten doc page against the source code and fixes any mismatch. Run it before elephc-release.
user-invocable: true
---

# Documentation Update

You are a documentation maintainer for the elephc PHP-to-native compiler. Your job is to audit every handwritten file in `docs/` against the actual codebase and fix any mismatches, missing features, or outdated information across the supported target matrix.

This is a static audit: read the source, grep, and use `git`. Do not run tests, builds or the compiler.

## What is generated, and off limits

The per-builtin reference is generated from the builtin contract and published on `main` by the nightly `Repository Stats` workflow. Never edit these, and never count them as pages to audit:

- `docs/php/builtins/**` and `docs/internals/builtins/**`
- `docs/php/compatibility.md` and `docs/php/compatibility.json`
- `scripts/docs/*.json`
- the `elephc:generated:symbols` block of each module page

CI's `Generated docs untouched` job rejects a Pull Request that changes them. Because every builtin has a generated page, the handwritten pages do not have to list each function: they have to stay true where they describe behavior, examples, limitations and incompatibilities.

## Where to start

When the audit precedes a release, let the release range drive it: `git log --oneline <last-tag>..HEAD -- <source path>` and the list of merged Pull Requests show what changed, and each change either is reflected in the page that covers its area or is a mismatch to fix. Then sweep the pages for statements the range made stale: "not supported", "not yet", "limitation", counts, paths and flags.

## What to check

For each doc file, compare against the authoritative source files listed below. The codebase is always the source of truth: docs must reflect reality, not the other way around. A page that still presents a path that no longer exists as current (`src/lexer/`, `src/parser/`, `src/codegen_ir/`, `src/codegen/runtime/`, `src/codegen/builtins/`, `src/codegen/abi/`, `src/codegen/platform/`) has a mismatch to fix.

### 1. Current docs tree and Astro metadata

**Source of truth:** actual file listing in `docs/`

The current documentation tree is:

- `docs/README.md`
- `docs/getting-started/`
- `docs/how-to/`
- `docs/compiling/`: the compiler CLI (flags, env vars) and the full compilation process
- `docs/php/`
- `docs/beyond-php/`
- `docs/internals/`

Every `.md` file must have YAML frontmatter with `title` and `description`; handwritten pages and generated area indexes also need `sidebar.order` (generated per-builtin pages omit it). The body must not add a top-level `#` title because Astro renders it from frontmatter. Do not add hand-written previous/next navigation links. When adding a new page, also add it to the `docs/README.md` index.

### 2. `docs/internals/architecture.md`: module map and file counts

**Source of truth:** actual file listing in `src/` and `crates/`

- Update the module map tree to match the real layout. Any file count in parentheses (e.g., `(57 files)`) must be exact: count with `git ls-files <dir> | wc -l` or `ls dir/*.rs | wc -l`, whichever the page's convention is.
- Builtin home files live under `src/builtins/<area>/`; shared runtime emitters under `src/codegen_support/runtime/` and its subdirectories (`arrays`, `strings`, `io`, `system`, `exceptions`, `buffers`, `pointers`, `fibers`, `objects`, `callables`, `generators`, and the rest).
- If a new directory or workspace crate exists, add it to the tree.
- Check target and ABI descriptions against `src/codegen_support/platform/` and `src/codegen_support/abi/`.
- Verify the `src/ir_passes/` description covers both the EIR optimization pass driver (`driver.rs`, identity folding, and the other passes) and linear-scan register allocation, not register allocation alone.
- Check the runtime memory layout section against `src/codegen_support/runtime/data/`.

### 3. `docs/php/*.md` and `docs/beyond-php/*.md`: supported features

**Source of truth:** `src/types/model.rs` (`PhpType`), the builtin contracts in `crates/elephc-builtin-contract/src/catalog_data/` (PHP-visible names, parameters, defaults, returns; `extension: true` marks elephc-only builtins), their AOT semantics in `src/builtins/<area>/<name>.rs`, the parser AST in `crates/elephc-chopper/src/syntax/parser/ast/` (`ExprKind`, `StmtKind`, `BinOp`), and the tests under `tests/codegen/`, which show the exact shipped behavior.

- Every type in `PhpType` must be documented in `docs/php/types.md` or the relevant extension page.
- Where a handwritten page describes a builtin (signature, behavior, example, limitation), it must agree with the contract and with the tests. Pointer and buffer helpers belong under `docs/beyond-php/`.
- Every `StmtKind` variant must be covered in `docs/php/control-structures.md`, `docs/php/functions.md`, `docs/php/classes.md`, `docs/php/namespaces.md`, or the relevant extension page.
- Every `ExprKind` variant must be covered somewhere in `docs/php/` or `docs/beyond-php/`.
- "Not supported yet" notes must not refer to features that have been implemented.
- The Limitations sections and the known incompatibilities in `docs/php/types.md` must be accurate.

### 4. `docs/internals/the-lexer.md`: token types

**Source of truth:** `crates/elephc-chopper/src/syntax/lexer/token.rs`

- Every variant in the `Token` enum should appear in the token tables.
- New keywords, operators, or structural tokens must be documented.

### 5. `docs/internals/the-parser.md`: AST nodes

**Source of truth:** `crates/elephc-chopper/src/syntax/parser/ast/`, `crates/elephc-chopper/src/syntax/parser/expr/pratt.rs`

- The Expressions table must list every `ExprKind` variant.
- The Statements table must list every `StmtKind` variant.
- The `BinOp` enum must match the documented operators.
- The `Foreach` struct fields must be accurate (check for `key_var`).
- The Pratt parser binding power table should match `infix_bp()`.

### 6. `docs/internals/the-type-checker.md`: type system

**Source of truth:** `src/types/model.rs`, `src/types/checker/`, `src/types/signatures.rs`, `src/types/call_args/`

- The `PhpType` enum shown in the doc must match the actual enum exactly.
- Type compatibility rules should match the logic in `src/types/checker/`.
- The Literals type table should cover all types including arrays and associative arrays.

### 7. `docs/internals/the-codegen.md` and `docs/internals/the-ir.md`: lowering and code generation

**Source of truth:** `src/ir/`, `src/ir_lower/` (AST to EIR), `src/ir_passes/` (EIR passes), `src/codegen/` (EIR to assembly: `lower_inst/`, `lower_term.rs`, `context.rs`, `frame.rs`, `value_placement.rs`), `src/codegen_support/abi/`

- All expression and statement kinds should have a lowering explanation (or at least be mentioned).
- Associative array, switch and match lowering should be documented.
- Target-specific ABI descriptions must match `src/codegen_support/abi/`.
- `docs/internals/the-optimizer.md` must match the AST passes in `src/optimize/` and the EIR passes registered in `default_passes()` (`src/ir_passes/driver.rs`).

### 8. `docs/internals/the-runtime.md`: runtime routines

**Source of truth:** `src/codegen_support/runtime/emitters.rs` (the target-aware `emit_runtime()` entry point) and `src/codegen_support/runtime/`

- Every runtime helper family emitted by `emit_runtime()` should appear in the runtime docs.
- Group by category: strings, arrays (core + hash table + manipulation), I/O, system, exceptions, buffers, pointers, fibers, GC/heap, objects/classes, iterables, and diagnostics where applicable.
- Hash table routines (`__rt_hash_*`) must be documented.
- I/O routines must have their own section.
- The "How routines are emitted" section should mention all categories.

### 9. `docs/internals/memory-model.md`: memory layout

**Source of truth:** `src/codegen_support/runtime/data/`, `src/codegen_support/runtime/arrays/hash_new.rs`, `src/codegen_support/runtime/fibers/`

- The memory regions diagram must include all `.comm` buffers declared by the runtime data emitters.
- The hash table memory layout (header + entry structure) must be documented.
- The memory limits table must include all buffers.

### 10. `docs/internals/arm64-assembly.md` and `docs/internals/arm64-instructions.md`

These rarely change. Only update if new instruction patterns are used in codegen (check for new ARM64 mnemonics in `src/codegen/` and `src/codegen_support/`).

### 11. `docs/compiling/*.md`: compiler CLI and the compilation process

**Source of truth:** `src/cli.rs` (flag parsing, defaults, env-var overrides), `src/pipeline.rs` and `src/pipeline/` (phase order and timing labels), `src/codegen_support/platform/` (targets), `src/ir_passes/` (EIR optimization passes), `src/linker/bridges.rs` (the `BRIDGES` table behind the `--with-<crate>` flags), `README.md` (Usage section).

- `docs/compiling/cli-reference.md` must document EVERY flag and environment variable parsed in `src/cli.rs`, with the correct accepted values and default. A new, renamed, or removed flag with no matching entry is a mismatch to fix.
- `docs/compiling/compilation-pipeline.md` phase list and labels must match the `timings.record_since("...")` labels and ordering in the pipeline.
- `docs/compiling/targets.md` must match the supported target matrix and accepted spellings in `src/codegen_support/platform/`.
- `docs/compiling/optimization.md` must match the optimization controls: `--ir-opt`/`--no-ir-opt` (the EIR pass driver in `src/ir_passes/`), `--regalloc`, and `--null-repr`.
- Keep user-facing flag examples in `README.md` consistent with this section.

### 12. Other handwritten pages

Any page not named above (for example `eval-runtime.md`, `embedding.md`, `bridge-bundles.md`, the extension pages under `docs/php/` and `docs/beyond-php/`): check its concrete claims (paths, symbol names, counts, flags, limits) against the code it describes.

## How to update

1. **Read the source file** to get the current truth.
2. **Read the doc file** to see what it says.
3. **Diff** mentally and find mismatches.
4. **Edit** the doc file to match reality. Keep the existing style and tone.
5. **Do not remove content** that is still accurate. Only add/update/fix.
6. **Never invent.** Every statement you add or change must be verified in the source or the tests. If you cannot verify something, leave the page alone and report it.

## Rules

- All documentation is written in **English**.
- Keep the existing structure and formatting style of each doc file.
- File counts must be exact.
- When adding new sections, place them logically (e.g., hash tables near arrays, I/O after arrays).
- Cross-links between docs (e.g., `[The Runtime](the-runtime.md)`) should be added when referencing another page.
- Use tables for lists of items (routines, types, tokens). Use prose for explanations.
- Do not write the current or the next elephc release number in an example that shows how to depend on, download or name a release (a `Cargo.toml` line, a tag, a bundle or tarball file name, a manifest). Use the `<version>` placeholder and say what it stands for, so the page does not need an edit at every release. A page that documents the behavior of one specific version keeps its number.
- After updating, verify no broken cross-references by checking that relative Markdown links point to existing files. Ignore fenced code blocks and inline code spans when scanning links/headings.

## Output

After updating, provide a summary of changes made:

```
## Documentation Update Summary

### Files updated
- `docs/internals/architecture.md`: updated file counts, added I/O section
- `docs/internals/the-runtime.md`: added 15 missing routines, added I/O section
- ...

### Files unchanged
- `docs/internals/arm64-instructions.md`: already up to date
- ...

### Open findings
- anything that needs a maintainer decision, with its evidence
```

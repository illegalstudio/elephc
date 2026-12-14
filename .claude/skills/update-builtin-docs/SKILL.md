---
name: update-builtin-docs
description: Regenerate and audit Elephc's generated builtin documentation from the shared builtin contract plus builtin! and eval_builtin! backend bindings, to verify it generates; the output is never committed in a Pull Request. Use when a change touches crates/elephc-builtin-contract, src/builtins, crates/elephc-magician/src/interpreter/builtins, builtin signatures, builtin lowering hooks, docs/php/builtins, docs/internals/builtins, scripts/docs/builtin_registry.json, or before opening a PR that changes PHP builtins.
---

# Update Builtin Docs

Run the same generation and audit sequence as the `builtins-docs-sync` CI job, to prove
the change still generates and validates. Use the repo root as the working directory.

The output is **not committed in a Pull Request**. The nightly `Repository Stats`
workflow regenerates these files from `main`, and CI's `Generated docs untouched` job
fails a Pull Request that changes them (CONTRIBUTING.md § "Generated documentation").
Finish with step 5.

## Workflow

1. Build the exporter that reads the shared contract joined to the compiler's
   `builtin!` and eval interpreter's `eval_builtin!` registries (an example target, so it can
   link the elephc-magician dev-dependency):

```bash
cargo build --example gen_builtins --features curl
```

2. Regenerate the JSON registries (functions, plus classes and constants in
   `symbol_registry.json`), the Markdown pages, the generated "Functions" blocks in
   the module pages, and the PHP comparison page:

```bash
python3 scripts/docs/extract_builtins.py --render --force
python3 scripts/docs/gen_module_sections.py
python3 scripts/docs/gen_php_comparison.py
```

3. Run the docs audits used by CI:

```bash
python3 scripts/docs/audit_builtins.py
python3 scripts/docs/elephc_builtins/validate_site_compat.py
python3 scripts/audit_builtin_eir_boundary.py --enforce-target-architecture
```

4. Inspect the generated changes: they are what the nightly run will publish once the
   change merges.

```bash
git status --short -- docs/php docs/internals/builtins scripts/docs/builtin_registry.json scripts/docs/symbol_registry.json
git diff --check
```

5. Put the generated files back, so the Pull Request does not carry them. Hand-written
   edits to module pages are kept; only their generated block is restored.

```bash
git fetch origin main
python3 scripts/docs/generated_docs.py restore --base origin/main --merge-base
```

   `restore` stages what it puts back. `check` compares commits, not the work tree, so
   when `git status` shows staged changes, commit them first, then confirm:

```bash
python3 scripts/docs/generated_docs.py check --base origin/main --merge-base
```

## Rules

- Treat `crates/elephc-builtin-contract` as the PHP-surface source of truth. Treat `src/builtins/` (`builtin!`) and `crates/elephc-magician/src/interpreter/builtins/` (`eval_builtin!`) as implementation bindings for the AOT and eval support dimensions respectively.
- Do not hand-edit generated builtin pages to fix drift; fix the registry, lowering metadata, or `scripts/docs/elephc_builtins/` generator inputs, then rerun the workflow.
- Never include the regenerated files in a Pull Request, and never push them to `main`
  by hand. To publish them before the nightly run, the maintainer dispatches the
  workflow: `gh workflow run traffic.yml --ref main`.
- A difference between the committed files and a fresh generation is expected on any
  branch that changes builtins, and on `main` between two nightly runs. It is not drift
  to fix.

---
title: check folded into scan by pipeline delegation (supersedes the entanglement rule-out)
author: Guillaume
date: 2026-12-07
branch: feat/scanner-v0
touches:
  - docs/compiling/cli-reference.md
  - docs/compiling/compilation-pipeline.md
  - docs/compiling/output-and-diagnostics.md
  - docs/compiling/scanner.md
  - examples/scan/main.php
  - src/cli.rs
  - src/pipeline.rs
  - src/scanner/mod.rs
  - src/scanner/report.rs
---

## Decided
- The `elephc check` COMMAND token was removed (user decision 2026-12-07): `elephc scan` is the single analysis command and it runs the full type checker. The `--check` build FLAG remains as a legacy migration aid (the compiler's own `Checked` line, exit 0/1) because ~40 process-level suites (phpext, cdylib, codegen) drive `--check` explicitly; their migration is a future clean-up.
- How the "type checker from scan" entanglement was resolved WITHOUT untangling compile_config: scanner::run() sets config.check_only = true and calls pipeline::compile. The scan carries itself as TWO states inside the existing analysis path — `scan` (new config field) and check_only — and hook points are: floor violation (reports AND exits -> scan stores it as a blocker finding), the sweep (collected right after autoload-prelude-probe, the last pre-prelude stage), and the `check_only` terminal after EIR lowering (scan validates iOS exports and prints its report and exits before the Checked line). Everything else — preludes, name resolution, checker, exits — is the pipeline's own code, so no stage was duplicated; the morning learning's rule-out ("requires compile_config's full prelude orchestration") is superseded by delegation: scan re-uses the orchestration instead of re-implementing it.
- Checker refusals are converted into blocker findings by `scanner::push_blocker` (one finding per bundled refusal, report still printed, exit by `--fail-on`); the pipeline's fail-fast exit 1 remains only for non-scan builds.

## Watch out
- The scanner state is a crate-root static (ACTIVE: Mutex<Option<Active>>), the same pattern as codegen::set_*; collect_sweep is called ONLY in scan mode and silently no-ops otherwise.
- The report meta line changed to "full analysis (frontend + type checker)"; the JSON schema stays schema_version 1 because the tiers are unchanged, but a checker-finding tier in a later version must bump it (CI threshold ambush).

## Deferred maintainability split
- Two files crossed the 500-line warning sign while implementing the correlated runtime-stub model: `src/prelude_prune/usage.rs` (symbol collection plus receiver dataflow with branch/loop/exception/eval states) and `src/global_decls.rs` (callable globals, by-ref modes, class/trait method metadata). Splitting the dataflow engine into `receiver_flow.rs` and the method/global metadata into a dedicated module is deferred to a follow-up cleanup PR so the behavioral review stays readable; the scanner session itself was split into `destinations`, `findings`, `options`, `types`, and `withholding` modules in this change, and the new stub prepass is split into `stub_prepass/closures.rs` and `stub_prepass/supplied_defaults.rs`, each a single-purpose exhaustive AST walker.
- `src/scanner/findings.rs` (1010 lines) also crossed the warning sign with four accumulated responsibilities — pre-prune sweep/session collection, post-reachability package refresh/reconciliation/dedup, autoloaded-statement extraction, and declared-manifest filtering — because those flows were kept together while the scanner contract stabilized. The planned follow-up split is `src/scanner/findings/{sweep,refresh,autoload,manifest}.rs` with no behavior change; this deferral is recorded here so mixed-concern growth stays bounded to that cleanup PR.

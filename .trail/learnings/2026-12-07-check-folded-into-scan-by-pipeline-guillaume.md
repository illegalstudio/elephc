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
- How the "type checker from scan" entanglement was resolved WITHOUT untangling compile_config: scanner::run() sets config.check_only = true and calls pipeline::compile. The scan carries itself as TWO states inside the existing analysis path — `scan` (new config field) and check_only — and hook points are: floor violation (reports AND exits -> scan stores it as a blocker finding), the sweep (collected right after autoload-prelude-probe, the last pre-prelude stage), and the `check_only` terminal (scan prints its report and exits before the Checked line, before export validation). Everything else — preludes, name resolution, checker, exits — is the pipeline's own code, so no stage was duplicated; the morning learning's rule-out ("requires compile_config's full prelude orchestration") is superseded by delegation: scan re-uses the orchestration instead of re-implementing it.
- Checker refusals keep the pipeline's fail-fast exit 1 (one proven problem first); exhaustive checker aggregation stays open (needs types::check recovery).

## Watch out
- The scanner state is a crate-root static (ACTIVE: Mutex<Option<Active>>), the same pattern as codegen::set_*; collect_sweep is called ONLY in scan mode and silently no-ops otherwise.
- The report meta line changed to "full analysis (frontend + type checker)"; the JSON schema stays schema_version 1 because the tiers are unchanged, but a checker-finding tier in a later version must bump it (CI threshold ambush).

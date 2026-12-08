---
title: "elephc scan V0: catalog sweep on the build's own detection paths"
author: Guillaume
date: 2026-12-07
branch: feat/scanner-v0
touches:
  - README.md
  - docs/README.md
  - docs/compiling/cli-reference.md
  - docs/compiling/scanner.md
  - examples/scan/.gitignore
  - examples/scan/main.php
  - src/cli.rs
  - src/entry.rs
  - src/lib.rs
  - src/linker/mod.rs
---

# elephc scan V0: catalog sweep riding on the build's own detection paths

## Decided
- `elephc scan FILE` is `build` in capability-report mode: one shared parser (`--scan` mode bit), no artifact, exit 0/1/2 (findings at `--fail-on=blocking|stub|advisory`; 1 = scan aborted by a pipeline fatal, matching the compiler's own diagnostic first).
- Need detection never invents rules: it reuses `program_uses_pdo/mysqli/surface` (the exact detectors of `PROBED_GROUPS`), contract requirements buckets (`elephc_builtin_contract::lookup` per `builtins::registry::names()`), and `autoload::prelude_probe` for vendor files. Bridge lib -> flag via `linker::bridge_flag_for_lib`, packages via the BRIDGE_NATIVE_PACKAGES table.
- A capability WITHOUT a managed package is not a finding (iconv, pdo, tz: auto-linked, nothing to declare). A capability WITH one is a "package" tier finding: `elephc native add curl`. First-site attribution via `opcache_prelude::detect::first_reference(Symbol::call_site)`, one walk per contract bucket through `resolved_program_references`; user-declared names are filtered with `program_declares_global` so a shadowed builtin is not attributed.
- `Build with:` / `Build after fixes:` only lists `Remediation::Flag` items: a package tier finding must not be answered with `--with-*` (packages are declared, not flagged).

## Tried and ruled out
- Calling the type checker from scan: it requires compile_config's full prelude orchestration (entanglement that only V2's per-function lowering refactor should untangle). V0 stays checker-free; the `--php-version` floor is the one real E1 source (`php_profile::floor_violation`).
- A contract field for runtime stubs (E2): most stubs are prelude declarations, not registry builtins; a scanner-owned manifest plus an audit gate comes with the stub-manifest task.
- `--html` inside V0: mockup frozen, delivery deferred until after the core lands.

## Watch out
- `fail()` exits the process, so CLI failure paths cannot be asserted from lib tests; scan tests cover parse-success shapes only (failure contracts belong to the process-level suite once #2637's `tests/cli_tests.rs` pattern lands).
- `detect::resolved_program_references` filters by resolved-name rules, so one walk per bucket is cheap; do NOT walk per builtin name.
- `cargo test --lib <filter>` matching several hundred tests still links one harness; the scan filter is `scanner::` (6 tests).

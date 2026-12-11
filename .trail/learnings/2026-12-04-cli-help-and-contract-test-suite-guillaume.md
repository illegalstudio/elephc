---
title: CLI help and contract test suite
author: Guillaume
date: 2026-12-04
touches:
  - AGENTS.md
  - Cargo.toml
  - README.md
  - docs/compiling/cli-reference.md
  - docs/compiling/native-dependencies.md
  - docs/internals/architecture.md
  - src/cli.rs
  - src/entry.rs
  - src/monitor/command.rs
  - src/native_deps/cli.rs
---

## Decided
- Bare `elephc` prints the command summary; `help <command>` and `<command> --help` / `-h` share one scoped reference.
- CLI contract tests live in `tests/cli_tests.rs` as a dedicated `[[test]]` target; parser tests live in `src/cli/tests.rs`.
- `--version` and `--print-capabilities` stop at a standalone `--`, so monitor target arguments are preserved.
- Information-flag precedence is version > capabilities > help; `help <topic>` accepts only `--all`, `-h`, `--help`.

## Tried and ruled out
- Keeping the old global help as the build reference: it split into a short summary plus `COMPILE_HELP`.
- Adding `Debug` to `MonitorCommand` just to call `expect_err`: tests use `.err().expect(...)` instead.
- A single integration test binary for CLI tests: a separate `[[test]]` target avoids rebuilding the large integration module tree.

## Watch out
- `cargo test --test cli_tests` does not compile `cfg(test)` code; run `cargo test --lib` for `src/cli/tests.rs` and the command modules.
- `tests/codegen/cli.rs` must assert build-scoped text against `build --help`, not the global summary.

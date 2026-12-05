---
title: Ember CLI styling and global presentation flags
author: Guillaume
date: 2026-12-05
touches:
  - src/terminal_style.rs
  - src/cli.rs
  - src/entry.rs
  - src/progress.rs
  - src/errors/report.rs
  - src/timings.rs
  - tests/cli_tests.rs
---

## Decided
- Call sites name a semantic role (`Brand`, `Link`, `Success`, `Warning`, `Error`,
  `Muted`, `Heading`), never a raw terminal color; `terminal_style` owns the palette.
- `--color auto|always|never` and `--ascii` are global presentation flags. `parse_args`
  strips them before command dispatch and validates `--color` once.
- `--quiet` suppresses progress decoration only; diagnostics stay colorized unless
  `--color=never` or `NO_COLOR` disables color. Plain output stays byte-identical.
- `--with CAP[,CAP...]` expands each name through the same `apply_capability` used by
  `--with-NAME`; `--instrument` and `--apm` are the primary monitoring spellings.
- `apm` and `trace stitch` are thin front-ends that rewrite into the existing monitor
  parser instead of duplicating its validation.

## Tried and ruled out
- Relying on `console::style` alone: it reads a process-global enabled flag that tests
  do not control. `paint_with` uses `force_styling(true)` after deciding capability.
- Coloring whole help lines or descriptions: it hides the command/flag hierarchy that
  makes the reference scannable. Only headings, command tokens, and flag specs are painted.
- Leaving `--color`/`--ascii` in the argument slice passed to each command parser: every
  parser would need its own branch, and some would reject the flags outright.

## Watch out
- ANSI escapes break width-based formatting. Pad or align the plain text first, then paint.
- `--color=always` must override `NO_COLOR`; explicit user intent wins over the environment.
- Parser tests cannot call `init_from_args` (process-global state) safely in parallel. Test
  the pure `paint_with` / `render_help_with` helpers, and use `tests/cli_tests.rs` for
  process-level color behavior.
- Help rendering must preserve visible characters exactly: strip ANSI from colorized output
  and compare it to the plain text.

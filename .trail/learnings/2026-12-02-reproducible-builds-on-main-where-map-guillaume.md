---
title: "Reproducible builds on main: where map order reached the output"
author: Guillaume
date: 2026-12-02
branch: fix/reproducible-builds
cost: { minutes: 1289, tokens: 7626588 }
touches:
  - src/ir_lower/program/spl_discovery.rs
  - src/types/checker/driver/functions.rs
  - src/ir_lower/tests/deterministic_output.rs
  - tests/codegen/deterministic_emit.rs
---

## Decided
Two std HashMap iteration orders reached the compiler output on main, and both are now sorted by name at the point of use.
1. lower_dynamic_constructor_thunks (src/ir_lower/program/spl_discovery.rs) walked module.class_infos; the thunk order fixed function order and every later L_eir_..._<N> label. Hit every program with a dynamic new or an eval.
2. resolve_unchecked_functions and resolve_function_variant_groups (src/types/checker/driver/functions.rs) walked fn_decls / function_variant_groups. Resolving a body specializes its callees' untyped parameters and the first call site seen discards a generic `array` hint, so __elephc_filter_parse_definition(array $definition) was array<mixed> in one build and a boxed array in another (the 10,264 vs 11,651 line __elephc_filter_array_handler). Reproduced cheaply with `<?php echo function_exists($argv[1] ?? 'strlen');` (--emit-ir --ir-opt=off, 5 distinct md5 in 12 runs).
Probe: build each program 3 times with `elephc build X.php --emit-asm` and count distinct md5. Before: 24 of 317 buildable programs varied; after: none. Diff per function block after normalising L_ label numbers (strip `_<digits>` inside L_ names); the first differing function names the construct.

## Tried and ruled out
- Other fixes from merge-main (loop-storage contract order in apply_loop_storage_contracts, extern_decls from extern_functions.values(), reflection method names): main already sorts the reflection ones, and for the other two no program, 12 EIR builds or 3 asm builds, ever differed, and a fixture written to hit them passed on unfixed code. Not ported, because a sort with no test that fails without it is unproven.
- Synthetic spans (Span::synthetic, process-wide counter, lines >= 1,000,000) are published as `_php_backtrace_next_line` immediates and `; @src line=` comments. Stable for one compile in one process, so left alone; they make two lowerings in ONE process differ, so src/ir_lower/tests/deterministic_output.rs masks them. Publishing 0 for synthetic spans would change what a backtrace through prelude code shows; not checked.
- An in-process unit test of the fn_decls order passed on unfixed code seven times of seven; only separate processes showed it (tests/codegen/deterministic_emit.rs).
- Comparing asm from two different temp dirs differs by the script path embedded in the listing: reuse one directory.
- `--web` rejects --emit-asm; compare the linked binary instead (needs ELEPHC_WEB_LIB_DIR and the bridge archives next to the binary).

## Watch out
- std seeds every HashMap separately: iterate one only through a sorted Vec or a BTreeMap when the order can reach emission, typing order, or label numbers.
- A bug of this kind shows as a shifted label number (`stack_ok_14722` vs `_14716`) long before the real difference; normalise labels first.
- iOS targets need `--emit staticlib` with --emit-asm.

---
title: "Reproducible builds: the extern name pool, and what the sorted order pins"
author: Guillaume
date: 2026-12-02
branch: fix/reproducible-builds
cost: { minutes: 1616, tokens: 8545998 }
touches:
  - src/ir_lower/program/metadata.rs
  - tests/codegen/deterministic_emit.rs
  - src/types/checker/driver/functions.rs
  - src/ir_lower/program/spl_discovery.rs
  - src/ir_lower/tests/deterministic_output.rs
  - src/ir_lower/tests/mod.rs
  - tests/codegen_tests_core.rs
  - ".github/traffic/clones-badge.svg"
  - ".github/traffic/clones.json"
  - benchmark/assets/hot-path-dark.svg
---

## Decided
- A third map order reached the assembly: `module.extern_decls` (src/ir_lower/program/metadata.rs) was built from `check_result.extern_functions.values()`, a randomly seeded HashMap. `dynamic_function_exists_candidates` in src/codegen/lower_inst/builtins/function_queries.rs walks it and interns every extern name in the string pool, so a program with a runtime function-name lookup (`function_exists($var)`) and an extern group in use (filter, tokenizer, uri) got a different pool order, and different `_str_N` labels after it, on every build. The list is now sorted by name where it is built. Nothing indexes into it by position; every consumer finds by name, tests `any`, builds a set, or already sorts (callables.rs), and web.rs only appends.
- Regression test: tests/codegen/deterministic_emit.rs, `--emit-asm` four times in one directory on a program with `function_exists($argv[1] ?? 'strlen')` plus `filter_var`. It needs the assembly: the string pool does not exist in the EIR, so the `--emit-ir --ir-opt=off` check used for the prelude-resolution cause cannot see this one.
- What the sorted prelude order pins: `__elephc_filter_array_handler` and `__elephc_filter_parse_definition` are the only two functions whose EIR signature varies across builds, in the third-cause fixture and in examples/pcntl (both prelude, no user function). Over 8 runs of the unfixed compiler: handler `input` php=array<mixed> 7/8 (third) and 6/8 (pcntl), else mixed or array; `definition` php=array<mixed> 5/8 (third) and 4/8 (pcntl), else the wide `Heap(Mixed) php=array`. The sorted order yields the wide `definition` (Heap(Mixed) php=array) and wide `input` (Heap(Mixed) php=mixed) every time, so the less common outcome on main is now the fixed one.
- User functions do not vary: a declared `array` parameter is stored as the packed/hash union, `declared && !generic_array_param` closes the widening gate in respecialized_param_types_for_call, and it stays `Heap(Mixed) php=array` whatever the callers pass. An untyped parameter called once with an array and once with a mixed value ends `php=mixed` whichever caller comes first, because `union_param_type(Array, Mixed)` is Mixed. A declared `array` parameter handed a mixed value is refused ("expects array, got mixed"), so the fixture casts with `(array)`.

## Tried and ruled out
- Sorting `apply_loop_storage_contracts` and the extern list in a separate commit as well: no listing varied because of the loop contracts.
- Reading the whole-binary codegen_tests_core result at face value: the three determinism tests failed in a 70 minute run only because another worktree rebuilt the shared target dir's `elephc` binary while it ran; the same three tests pass in a run of their own.

## Watch out
- The precise-versus-wide choice for a prelude `array` parameter is made by `param_specialization_seen` and by whether the callee's signature is still the generic `Array(Mixed)` hint (the first call site's argument is adopted: `Array(Mixed)` stays precise, the packed/hash union becomes the wide `php=array`) or already published as that union (the gate is closed). A trace showed both states inside one build; which event publishes the final signature was not pinned down.
- Do not trust `cargo test --test codegen_tests_core` on a target dir other sessions build into: the CLI tests run whatever `elephc` binary is there.

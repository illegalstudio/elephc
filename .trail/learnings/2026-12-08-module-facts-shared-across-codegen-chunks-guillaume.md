---
title: Module facts shared across codegen chunks
author: Guillaume
date: 2026-12-08
branch: m3-perf
touches:
  - build-rel.log
  - build0.log
  - build1.log
  - build2.log
  - build3.log
  - build4.log
  - build5.log
  - build6.log
  - det-test.log
  - det2.log
---

## Decided
Pure, label-free whole-module facts (ancestors, callable target bases, static index, module_callable_index, is_a index, key indexes) live in one Arc<ModuleFacts> (src/codegen/shared_state/module_facts.rs) handed to every parallel chunk by module_preset/apply_module_preset, so each is built once per module instead of once per chunk (old code: module_callable_index built 150 times on a 1274-body fixture).

## Tried and ruled out
Comparing two in-process codegen runs byte for byte: Span::synthetic draws from a process-global monotonic counter, so @src line comments and some immediates differ between runs of one process. Determinism is checked across processes (tests/compiler_determinism_tests.rs) with the same source path for every run; separate directories differ only by the embedded path.

## Watch out
Anything that names a chunk-local label or data entry (scope inventories, scope_instance_tables, instance_scan_tables, scoped static-case memos) must stay per chunk. Counter tests that run the parallel pass need at least 256 bodies and the thread-local counters only see the main thread; use the Drop-recorded LAST_FACT_BUILDS and CHUNKS_MERGED.

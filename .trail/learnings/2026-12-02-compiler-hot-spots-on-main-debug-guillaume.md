---
title: "Compiler hot spots on main: debug validation, hidden directives, concat reset, class scans"
author: Guillaume
date: 2026-12-02
branch: perf/compiler-hot-spots
---

## Decided
- The dev-profile compiler's time on the eval one-liner (86.2G instructions retired on origin/main bf66a8892a) was four things, fixed in four commits to 57.6G: debug validation after every pass (driver.rs now validates after a pass that reports a change plus once on exit, whose panic says no reporting pass is to blame), ConcatResetElim building a numeric_domain::NumericInputs per queried value (one per ConcatInertAnalysis now, queried with prove()), the hidden-directive scan (codegen_support/visibility.rs, byte scan, same text), and class scans (ClassNameScope memoizes runtime_referenced_class_names per module; dynamic_instanceof_class_names builds the emitted-method key table once).
- Each fix has a counting test: validate_function_call_count (ir::validator, test-only), numeric_domain::inputs_created, the PREFIX_COMPARISONS counter in visibility.rs, class_name_computations and emitted_key_builds in runtime_metadata/classes.rs.
- ClassNameScope is keyed by module address and restores the previous scope on Drop; it is entered in generate_user_asm_from_ir_with_options_and_features. A cached HashSet clone keeps the original hasher, so iteration order of the clone differs from a freshly computed set; no output changed in 292 compared programs.

## Tried and ruled out
- Collecting hidden-directive symbols when lines are emitted: the listing is assembled from the emitter, the data section, the runtime data and native-reference metadata, and several write .globl directly, so it touches every emitter. The single pass is cheap instead; it is still about 600 of 17,000 samples (memchr per line, memcmp in CharSearcher), the next lever if it matters.
- Reading the sample alone: ConcatResetElim's cost was not in its own passes but in numeric_domain::numeric (address_escaping_slots, compute_dominance rebuilt per value); only a sample of the callee showed it.
- Using the two-build baseline filter alone: ex_mysqli-crud agreed across two baseline builds yet is nondeterministic (two outputs, `_class_ctor_26_4` and `_class_ctor_38_4` swap order, about 25% vs 75%). Build the baseline eight times when a single diff appears.

## Watch out
- The eval program's assembly differs between baseline runs (5,770,160 or 5,770,271 lines); compare normalised sorted multisets and expect 1,197 differing lines between two baseline builds. After the change, one baseline variant matched with 0 differing lines.
- Instructions retired for `<?php echo 1;` varies 250M to 390M between runs of the same binary (runtime cache state); use the larger programs for comparisons.
- `--web` cannot be combined with --emit-asm; a --web build leaves main.s next to the source even though the link fails without the elephc_web bridge.
- Remaining costs on the eval one-liner (main-thread samples of 16,967): ir_lower 6,130 (lower_referenced_builtin_datetime_methods 2,546), optimize_module 2,186, emit_callable_argument_normalizer 1,230, emit_inline_mixed_callable_descriptor_value 982.

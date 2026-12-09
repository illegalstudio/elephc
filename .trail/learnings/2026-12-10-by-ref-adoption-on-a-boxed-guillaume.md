---
title: By-ref adoption on a boxed receiver (a0acedab4b) and undefined class constants
author: Guillaume
date: 2026-12-10
branch: m3-rebase
id: l-27fdbf78
scope: repo
status: active
src: agent
touches:
  - src/stdclass_by_ref_walk.rs
  - src/ir_lower/expr/property_access.rs
  - src/ir_lower/expr/constants.rs
  - src/types/checker/inference/expr/class_refs.rs
---

1) src/stdclass_by_ref_walk.rs iterator_rewrite emits a spanless '$tmp = &$ao->__elephc_storage_ref()'. On a boxed or nullable receiver no callee signature was recovered, so lower_ref_assign_call never adopted the staged ref cell and the write went to a detached copy. Fixed by ReferenceCallContext.resolved_by_ref (set for MethodCall/StaticMethodCall/FunctionCall sources): the by-ref callee is resolved by declared class, so the staged cell is adopted. Regression: test_reference_assignment_from_a_by_ref_method_on_a_boxed_receiver_adopts_the_cell (php -n prints 55). 2) An undefined class constant is php's run-time Error, not a checker refusal: infer_scoped_constant_access returns Mixed (static:: keeps the fault), lowering emits runtime constant('C::NAME') via lower_unresolved_class_constant, and the effect model marks the fetch may-throw (optimize/effects.rs, declared_class_constant_names). Unblocks vendor/symfony/polyfill-intl-normalizer Normalizer.php:124 (defined('Normalizer::NONE') && Normalizer::NONE). Consequence: demotion notes no longer exist for constants, so autoload_runtime_faults and closed_world match-round tests count fewer notes/rounds.

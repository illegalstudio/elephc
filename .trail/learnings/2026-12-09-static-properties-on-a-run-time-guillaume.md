---
title: Static properties on a run-time class resolve to an is_a ladder before type checking
author: Guillaume
date: 2026-12-09
branch: m4-dynstatic
id: l-6f164613
scope: repo
status: active
src: agent
touches:
  - tests/codegen/support/compiler.rs
  - src/codegen_support/runtime_features.rs
  - src/ir_lower/program/spl_lowering.rs
  - src/ir_lower/stmt/control_exit.rs
  - src/codegen/lower_inst/local_stores.rs
  - src/types/checker/referenced_static_widening.rs
  - src/ir_lower/expr/function_calls.rs
---

## Decided
A static property reached through a run-time class ($c::$p) is resolved before type checking into an is_a ladder over the classes that declare it, so every form (write, compound, ++, isset, refs, element ops) reuses the named-class path. The parser keeps StaticReceiver::Dynamic instead of rewriting reads to ReflectionClass.
return A::$p in a by-ref function used to fall into the copying arm of lower_reference_return. A static slot is a raw typed .data symbol, not a managed cell, so AcquireRefCell now takes an operand defined by LoadStaticPropertyRefCell and publishes a zero lease (the slot lives for the whole process). Only a slot whose payload matches the declared result is shared. An UNTYPED static is php mixed: referenced_static_widening (checker pre-pass, before bodies are checked) stores it as a Mixed slot when it is the source of =&, returned from a by-ref function, passed to a by-ref parameter of a named function, or addressed through a run-time class. Declared-typed statics keep their typed slot.
f(g()) with g by-ref returning bound to a by-ref parameter now binds a hidden local with =& (lower_by_ref_call_result_args) instead of copying, and raises no notice, like php.

## Tried and ruled out
Doing it per form in the checker and lowering: too many sites. Reading through ReflectionClass: cannot write.

## Watch out
Dynamic instanceof asked for pcre2 because two scans kept the whole builtin class universe, RegexIterator included; the metadata now skips the regex iterators unless regex is enabled. The codegen test harness mirrors pipeline::compile by hand, so a new pass must be added to tests/codegen/support/compiler.rs and projects.rs. A reference taken across candidate classes whose static types differ is rejected by the checker (known limit).

In the code: src/dynamic_static_props/, src/codegen_support/runtime_features.rs, src/ir_lower/program/spl_lowering.rs
Checker FunctionSig entries are not registered when the pre-pass runs: read by-ref parameters from the FunctionDecl nodes. A static passed by reference to a METHOD parameter is not covered yet. A declared-typed static still refuses a reference store of another type (php throws TypeError). The oop binary fails 3 lexical_property_defaults, 4 datetime and the libxml2-linking dom tests identically on the m3-rebase tip.

## Ruled out
A compile refusal for a slot whose payload differs from the declared result: a refusal where code used to compile is a regression.

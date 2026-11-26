---
title: By-reference write-back through run-time callables
author: Guillaume
date: 2026-11-26
branch: bead-byrefwrite3
touches:
  - src/ir_lower/expr/descriptor_native_selections.rs
  - src/ir_lower/expr/property_access/reference_arguments.rs
  - src/types/checker/inference/expr/calls_objects.rs
---

decided: an element or property handed to a callable resolved only at run time asks the callable's passing mode (one shared query per place argument, none for a statically known callee, call_user_func or array builtins). The by-reference edge binds element places with `$alias = &place` (so COW, vivification and typed-property errors are the ordinary ones) and property places by copy-in then an ordinary assignment back after the call (readonly and hooked properties throw php's Error when bound). Typed arrays that cannot hold a reference (static-property lists) use the same copy-in.

watch out: the local holding an element root must be normalized to hash storage BEFORE the passing mode splits the control flow (promote_by_ref_foreach_source in descriptor_native_selections::widen_element_root_local). Converting it only inside the by-reference edge leaves the read edge reading a hash from list storage: empty values and a bus error for a callee that takes the place by value, on a list local passed as `$cb($a[$k])`.

watch out: the checker must promote the declared property an element place roots in (promote_ref_element_root) whatever type it inferred for it: an untyped `$cell = null` later assigned an array infers as null, and the array-like gate of is_addressable_ref_array_receiver skipped it, failing in codegen with "load_prop_ref_cell on non-reference property". SimpleXML selections must be skipped there (a promotion recorded on SimpleXMLElement changed the program-wide behaviour of direct by-reference calls).

ruled out: a call-computed index as a replay guard on the whole place: only the receiver chain is evaluated twice (once for the XML-or-ordinary dispatch, once by the binding); the index runs in whichever arm is taken, once.

open: a clone taken after an element of a property array was bound by reference shares the bound cell with the original (also with plain `$r = &$o->items[0][0]`, at the base commit); a static property typed as an int list written with another type through a callable stores 0 (a direct call raises a TypeError there); hooked properties named dynamically (`$h->$p`) are not rejected at the bind; test_simplexml_reference_arguments_materialize_missing_paths_bundle prints `replacement` for `(string)$xml->missing` in the whole-program shape with an eval-using function (fails at the base commit too).

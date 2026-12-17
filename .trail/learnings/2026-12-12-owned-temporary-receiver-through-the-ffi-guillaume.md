---
title: Owned temporary receiver through the FFI CData guard
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-cd29d50c
scope: repo
status: active
src: agent
touches:
  - src/ir_lower/expr/nullable_method_calls.rs
  - tests/codegen/runtime_gc/destructor_cleanup.rs
---

lower_guarded_cdata_method_call stored the receiver in a hidden owned slot after acquire_if_refcounted, on the premise that the input is a borrowed local load. A mixed-typed call result used as the receiver (make(): mixed; make()->args([])) already owns its reference, so the extra acquire was never released: the discarded fluent temporary never reached __destruct at the end of its statement. Symfony's ServicesConfigurator::set(...)->args(...) chain keeps the final ServiceConfigurator as a temporary and relies on its destructor to call ContainerBuilder::setDefinition, so secrets.local_vault was missing from the container (probe printed yes for the first three ids, no for the last). Store an owning temporary as-is and acquire only a borrowed receiver. Evidence: reducer now prints Dx;after; where the previous compiler printed after;Dx; (destructor deferred to shutdown); the narrow DI probe prints secrets.local_vault=yes; regression test test_cdata_guard_moves_an_owned_mixed_receiver_to_its_destructor in tests/codegen/runtime_gc/destructor_cleanup.rs. Separate finding, tracked as elephc-tbhe: an array argument to the same guarded mixed-receiver method still leaks its literal array (heap debug: kind=2 refs=1 length=1), while int and string arguments are clean; this pre-exists and was masked by the receiver leak.

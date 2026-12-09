---
title: Closure bodies must inherit speculation in the repr fixpoint
author: Guillaume
date: 2026-12-08
branch: m3-lower
---

Closure bodies are lowered in a fresh LoweringContext (speculating=false). Inside lower_region_at_type_fixpoint's discarded speculative pass they still ran full fixpoints, doubling work per closure nesting level. function.rs INHERITED_SPECULATION thread-local now carries parent.is_speculating() into the child. Counter test: ir_lower/tests/region_lowering_complexity.rs. Depth 1..6 region lowerings 172,216,304,480,832,1536 -> 167,190,219,254,295,342. EIR byte-identical.

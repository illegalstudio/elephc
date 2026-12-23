---
title: Float array reads stay unboxed only where float arithmetic consumes them
author: Guillaume
date: 2026-12-22
branch: wip/float-array-reads
id: l-6cfcbfa5
scope: repo
status: active
src: agent
---

## Decided
A float element read is left unboxed only when its consumer is float arithmetic or a (float) cast: there PHP's null for a missing key equals 0.0. Comparisons, assignments, calls and returns keep the boxed read so null stays observable.

## Tried and ruled out
Widening the filled-array proof: benchmark loops read arrays the proof cannot cover. Two possibly-missing reads added together give int 0 in PHP, not float 0.0, so a pair stays unboxed only when its own result is consumed by float arithmetic.

## Watch out
Making more float arrays keep float storage also sends them through the skipped-slot (hash-backed) paths; every list of "promotable" element types must include float, not only int.

In the code: `lower_float_consumed`, `ctx.float_consumed`, `promotable_element`.

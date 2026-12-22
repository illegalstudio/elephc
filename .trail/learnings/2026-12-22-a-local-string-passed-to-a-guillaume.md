---
title: "A local string passed to a call is lent, not copied"
author: Guillaume
date: 2026-12-22
branch: wip/string-quadratic
cost: { minutes: 30, tokens: 379624 }
id: l-8ae3e582
scope: repo
status: active
src: agent
touches:
  - src/ir_lower/expr/borrowed_local_args.rs
---

## Decided
A by-value string read from an ordinary frame local is passed without a copy when no argument binds that local by reference and nothing evaluated later in the call can write it. A lifetime pin of a string duplicates its bytes, so scan loops were quadratic.

## Tried and ruled out
A refcount increment as the pin: releasing a string slot frees the block whatever its count, so strings stay uniquely owned.

## Watch out
There are several independent places that protect an evaluated argument (positional user calls, positional builtin calls, named calls, the pre-coercion publish loop, the post-call owner roots). Missing one silently brings the copy back.

In the code: `src/ir_lower/expr/borrowed_local_args.rs`, `ctx.borrowed_argument_loads`; builtins whose result may view an argument keep the pin.

---
title: PHP 8.6 error_include_args first docref warning path
author: Guillaume
date: 2026-11-29
branch: feat/php-8.6-support
touches:
  - src/error_args_prelude.rs
  - src/ir_lower/expr/function_calls.rs
  - src/codegen_support/runtime/io/file_get_contents.rs
  - src/codegen_support/runtime/data/fixed.rs
  - tests/codegen/php86_error_include_args.rs
  - docs/php/php-8.6.md
---

## Decided
- Implement `error_include_args` for `file_get_contents()`'s "Failed to open stream" docref warning first: the EIR lowering calls an injected `__elephc_error_args_begin(...)` formatter with the already-evaluated operands, the formatter stores the php-src-shaped argument list in the hidden `$__elephc_error_args` global, and `__rt_file_get_contents` emits `Warning: file_get_contents(<args>): Failed to open stream` when the global holds a string.
- Format in PHP, not assembly: strings use php-src's `smart_str_append_scalar` escaping (backslash/control escapes, `\xHH`, `\e`, default 15-byte truncation plus `...`), with `NULL`, `true`/`false`, decimal ints/floats (`1.0` keeps `.0`), `Array`, `Object(Class)`, enum `Class::Case`, and `Resource id #N`. The directive is read through `ini_get()` inside the helper, so `ini_set()` and `--ini` both work; 8.5 never injects the prelude and keeps the static warning.
- The EIR lowering emits a **single variadic-tail array operand** for the helper, not one operand per argument: the callee has one variadic parameter and the backend rejects `call to ... with N args for 1 params`.
- Register the helper names with `PreludeInventory::record_required_function`: the AST reachability pass cannot see the EIR call sites and would prune them. Also require both helper names in `ctx.functions` before emitting begin/end, so internal preludes that call `file_get_contents` without the formatter injected (SimpleXML) do not fail codegen.

## Tried and ruled out
- Calling `spl_object_hash`/`__rt_*` formatters from assembly: the argument values are EIR operands, not registers at the warning site, and the PHP formatter is far easier to keep php-src-exact.
- Storing the formatted args in a raw assembly buffer: the helper writes a normal PHP global (boxed Mixed cell); the runtime reads the same `ir_global_symbol` and unboxes tag 1, so no extra ABI.
- Formatting only constant arguments: the operands are already evaluated SSA values, so the formatter handles dynamic strings/ints/bools the same way.

## Watch out
- The hidden global must be declared with `global $__elephc_error_args;` in both helper functions. Without it the assignment creates a function local and the runtime warning stays static (observed as `missing` in a `$GLOBALS` probe).
- The runtime cache is content-keyed; a stale local object can hide a runtime-emitter change. Rebuild/clear `~/.cache/elephc` when testing warning changes.
- Remaining docref producers (`fopen`, `unlink`, wrappers, prelude warnings) still use static text; the roadmap has a follow-up item.

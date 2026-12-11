---
title: NUL bytes in path and command arguments are refused per builtin
author: Guillaume
date: 2026-11-29
branch: fix/security-audit-hardening
cost: { minutes: 91, tokens: 259158 }
touches:
  - CONTRIBUTING.md
  - docs/internals/the-ir.md
  - docs/php/system-and-io.md
  - src/builtins/io/chdir.rs
  - src/builtins/io/chgrp.rs
  - src/builtins/io/chmod.rs
  - src/builtins/io/chown.rs
  - src/builtins/io/clearstatcache.rs
  - src/builtins/io/copy.rs
  - src/builtins/io/disk_free_space.rs
---

## Decided
- A builtin declares its C-string arguments with `path_args:` in `builtin!` (`THROW_ARG_0`, `THROW_ARGS_0_1`, `FALSE_ARG_0`, or `PathArgument::throw(n)`). `lower_registry_call` wraps each declared `Str` operand in `StrNulGuard` (throws php's ValueError, message built from the contract's function and parameter names) or `StrNulToEmpty` (read-only queries answer false). Every route passes there: direct calls, first-class callables, call_user_func, string callables.
- The guard result is a borrowed forward of the operand; a literal without NUL is left as its `ConstStr` and costs nothing.
- `resolve_builtin_effects` adds MAY_THROW for a Throw argument that may hold a NUL, so a try block holding only that call is kept.
- hash_file follows `--php-version`: `#1 ($algo)` up to 8.5, `#2 ($filename)` from 8.6 (php-src#23534).

## Tried and ruled out
- Checking inside `__rt_cstr`: it also serves numeric parsing, sprintf and preg, where a NUL is legal, and it does not know the function or parameter name.
- Folding the scan away at codegen for literals: it broke linking of every literal-path program, because the file builtins specialise on the `ConstStr` operand. The literal is skipped in the semantic lowering instead, and the requirement resolvers treat a literal WITH a NUL as a dynamic path.

## Watch out
- A new builtin that hands a string to libc must declare `path_args`; a unit test checks the declared indexes, not that none is missing.
- SPL classes (SplFileObject, SplFileInfo, DirectoryIterator) and prelude functions reach the inner builtin, so the path is refused but the message names the inner function. eval() refuses the path too but returns false where php throws.
- putenv("A=b\0c") returns true in php (strchr stops at the NUL); elephc returned false before this change.

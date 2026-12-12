---
title: NUL-byte policy moved to the contract; mark worklist freed per collection
author: Guillaume
date: 2026-11-30
branch: fix/security-audit-hardening
cost: { minutes: 110, tokens: 621585 }
touches:
  - CONTRIBUTING.md
  - crates/elephc-builtin-contract/src/lib.rs
  - crates/elephc-builtin-contract/src/spec.rs
  - crates/elephc-magician/src/interpreter/builtins/filesystem/fsockopen.rs
  - crates/elephc-magician/src/interpreter/builtins/registry/mod.rs
  - crates/elephc-magician/src/interpreter/builtins/spec.rs
  - docs/internals/memory-model.md
  - docs/internals/the-runtime.md
  - docs/php/system-and-io.md
  - src/builtins/io/chdir.rs
---

## Decided
- The NUL-byte policy for path, command and host arguments now lives once in the neutral contract, `crates/elephc-builtin-contract/src/path_arguments.rs` (`BuiltinContract::path_arguments()`, `path_nul_message`). The `path_args:` key of `builtin!` is gone. This replaces the per-builtin declaration described in the 2026-11-29 learning on NUL bytes: the eval interpreter needed the same table, and two declarations would drift.
- The compiler reads the table in `lower_registry_call`; the interpreter applies it in `eval_refuse_path_nul` (registry/mod.rs), ahead of every builtin implementation. A positional direct call to a builtin with path arguments is routed through the evaluated-argument path so the one check covers it; the by-reference `fsockopen` route asks by hand.
- Classes and preludes that call an inner builtin carry their own guard so the message names php's public entry point: `s_reject_nul_byte` (synthetic_class.rs) and `with_nul_refusal` (builtin_spl_classes/common.rs) for SplFileObject, SplFileInfo, the directory iterators, Phar, tidy, XMLWriter and DOMDocument::load.
- A lowering that inspects the DEFINITION of a path operand must call `str_nul_guard_source` first. `static_string_prefix` (phar_read.rs) did not, so `file_get_contents('zip://' . $f . '#e', false, $ctx)` stopped compiling ("cannot honor a stream context on this read"). `StrNulToEmpty` is not looked through: its result may be "".
- The collector's mark worklist is freed at the end of every collection (`__rt_gc_mark_stack_release`, called by `__rt_gc_finish_candidates`). A hosted PHP extension keeps native globals in a state image that is discarded at shutdown, so a libc block referenced only from a runtime global leaks there: the phpext host SDK jobs reported 2048 bytes.

## Tried and ruled out
- Keeping the worklist for the process lifetime like `_gc_candidates_*`: those vectors are allocated only under `--web`; the worklist is allocated in every mode, including a hosted extension, and no teardown hook exists for runtime-owned libc buffers.
- Looking through the guard in every ConstStr inspector: the guard is only emitted for a non-literal or a literal holding a NUL, and neither may be specialised as a clean literal.

## Watch out
- A new runtime global that owns libc memory leaks in a hosted extension unless a routine frees it before the call returns. Local runs do not show it: php here has no embed SAPI, so only CI's `phpext-host-sdk-*` jobs (valgrind, macOS leaks) catch it.
- A name filter (`io:: exec`) missed the zip tests the guard broke. Run the whole `codegen_tests_ext` binary for a change in shared lowering.
- Preludes with a PHP oracle text (tidy, xml, zip) need the same guard line in the oracle or the parity test fails.
- `gc_collect_cycles()` answers 0 on the first call and twice php's count afterwards on a 500-pair cycle probe; elephc 0.27.9 does the same, so it predates this branch.

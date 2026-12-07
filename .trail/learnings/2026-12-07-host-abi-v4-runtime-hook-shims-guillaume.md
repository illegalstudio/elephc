---
title: Host ABI v4 runtime hook shims and bootstrap
author: Guillaume
date: 2026-12-07
branch: feat/host-abi-rust-bindings
touches:
  - ".plans/host-abi-v4.md"
  - src/codegen_support/runtime/emitters.rs
  - src/codegen_support/runtime/mod.rs
  - src/codegen_support/runtime_features.rs
  - src/codegen_support/runtime/host_abi.rs
---

## Decided
- The runtime emits C-ABI shims for box_null/bool/int/float/string, unbox, string_view, retain and release, plus elephc_host_abi_bootstrap. The bootstrap builds the 80-byte RuntimeHooks table on the stack and calls elephc_host_abi_install_hooks.
- Simple boxing shims tail-call __rt_mixed_from_value; unbox/string_view use a frame and call __rt_mixed_unbox; retain/release call __rt_incref/__rt_decref_mixed and return status 0.
- Every shim is a C entry via label_global_c_entry, so x86_64 gets the SysV callee-saved wrapper. The runtime feature bit is RuntimeFeatures::host_abi (cache bit 22).
- The full runtime with host_abi enabled assembles for macos-aarch64, ios-arm64, ios-sim-arm64, linux-aarch64 and linux-x86_64 under clang -target.

## Tried and ruled out
- Calling __rt_mixed_from_value directly from Rust: internal register ABI, not C ABI; the shims are the adapter.
- A static .data hook table: the bootstrap stack table avoids data-section directives and target pointer relocations.
- emit_symbol_address for the internal shim pointers: in PIC it uses the extern/GOT path and symbol prefix; use emit_local_symbol_address instead.

## Watch out
- AArch64 box x0=tag x1=lo x2=hi; x86_64 box rax=tag rdi=lo rsi=hi. Unbox is x0->(x0,x1,x2) on AArch64 and rax->(rax,rdi,rdx) on x86_64.
- Tail-calls in box shims must not clobber x30; retain/release/unbox/string_view save x29/x30 in a frame.
- The bootstrap is emitted but not called from elephc_init yet, and the bridge is not linked in v4 mode; that is the next wiring step.

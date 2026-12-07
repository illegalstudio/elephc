---
title: Host ABI v4 runtime hooks and string bridge
author: Guillaume
date: 2026-12-07
branch: feat/host-abi-v4-scaffolding
touches:
  - ".plans/host-abi-v4.md"
  - Cargo.lock
  - Cargo.toml
  - crates/elephc-host-abi/src/lib.rs
  - crates/elephc-host-abi-runtime/Cargo.toml
  - crates/elephc-host-abi-runtime/src/lib.rs
  - crates/elephc-host-abi/src/hooks.rs
---

## Decided
- RuntimeHooks is a versioned repr(C) table of function pointers: box_null/bool/int/float/string, unbox, string_view, retain, release. Cell id 0 is invalid.
- The bridge crate elephc-host-abi-runtime owns the generation-checked HandleTable; the generated runtime owns the cells. Scalars stay inline in elephc_value; only handled tags allocate table entries.
- elephc_string_new boxes an owned cell then inserts it; retain calls the runtime then the table; release calls the table then the runtime. The bridge staticlib is not linked yet; the real __rt_host_* hooks and --emit-abi 4 are next.
- Beads .4 string slice delivered; arrays and the real runtime hook emission remain.

## Tried and ruled out
- Calling __rt_mixed_from_value directly from Rust: it uses an internal register convention (x0 tag / x1 lo / x2 hi, rax/rdi/rdx on x86_64), not the C ABI, so a runtime hook shim is required.
- Reusing the Magician eval boxed-cell ABI: it couples the host ABI to the interpreter.
- Making the bridge no_std: it needs Mutex and staticlib state; the contract crate stays no_std, the bridge uses std.

## Watch out
- mock_string_view returns a pointer into a Vec; the cell must stay alive while the host borrows it. A real hook must document the same borrow window.
- The bridge STATE and the mock MOCK are separate mutexes; tests serialize with TEST_LOCK to avoid cross-test state.
- elephc_host_abi_install_hooks is a new no_mangle symbol; keep it out of the public cdylib allowlist.

---
title: Host ABI v4 review and Phase 0 Rust bindings
author: Guillaume
date: 2026-12-07
touches:
  - docs/README.md
  - docs/beyond-php/cdylib.md
  - examples/cdylib/README.md
  - src/exports.rs
  - src/pipeline/artifact_io.rs
  - src/pipeline/backend.rs
  - src/pipeline/output.rs
  - tests/cdylib_tests.rs
  - ".plans/host-abi-v4.md"
  - docs/beyond-php/rust-host.md
---

## Decided
- Four external reviews (GLM 5.3-flash, MiniMax M3.1-flash, Mistral Large 4, GLM 5.4) all said ACCEPT WITH CHANGES. The public v4 value is an opaque 16-byte handle (context id + slot + generation) into a per-context table, never a raw pointer with host-writable OWNED/BORROWED flags.
- v4 uses a stable public tag enum, not the internal runtime tags (Mixed cells are 24 bytes; tags 0..13 evolve).
- v3 symbols and prototypes stay byte-identical; v4 entry points get new names, and --emit-abi 3 remains.
- Ship Phase 0 now: generated lib<stem>.rs bindings for ABI v3, emitted beside lib<stem>.h. v4.0 rich values are single-context; v4.1 adds real contexts/threads.
- Do not merge feat/runtime-context-zts: it is 6,963 commits behind origin/main (2026-07-31 fork, 113-line cdylib stub, SP-based owner cookie). Replay contexts on main.
- Beads: epic elephc-98f7, Phase 0 tasks .1/.2 closed; .3-.11 are the v4 plan. Spec: .plans/host-abi-v4.md.

## Tried and ruled out
- Raw pointer payload + host-editable ownership flags: elephc_free jumps to __rt_heap_free_safe, which frees any recognized runtime pointer, so a forged/copied flag is a double-free.
- Mirroring internal tags into the ABI: the tag table has changed repeatedly (tagged scalars, tag 12, pointer arrays) and Mixed is a 24-byte self-referential cell.
- Making elephc_last_error take a context parameter: v3 declares elephc_last_error(void); in-place signature changes break every existing host.
- Building v4 on the ZTS branch: it predates the current ABI-v3 cdylib layer, and main still uses x28/r15 as scratch.

## Watch out
- Zero-argument string exports: the first Rust renderer emitted `sys::f(, &mut out...)`; the fix builds the argument list as a Vec and appends the two output pointers. Keep the fixed_label regression test.
- Wrappers take `&Runtime` and `Runtime` is !Send/!Sync (v3 is single-threaded); the refcount delays elephc_shutdown until the last guard drops.
- A host can compile the generated module with `-D warnings` because generated items carry `#[allow(dead_code)]`.
- On macOS ld64 prefers libauth.dylib over libauth.a in the same search directory even with `static=auth`; separate the build forms.
- gc_host_roots is phpext-only today, and the cdylib boundary decrefs the escaping Throwable after copying its message; v4 take_exception and host roots need that work.

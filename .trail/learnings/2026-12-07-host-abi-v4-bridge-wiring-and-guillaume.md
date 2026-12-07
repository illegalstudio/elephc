---
title: Host ABI v4 bridge wiring and cdylib E2E
author: Guillaume
date: 2026-12-07
branch: feat/host-abi-rust-bindings
touches:
  - ".plans/host-abi-v4.md"
  - crates/elephc-host-abi-runtime/src/lib.rs
  - docs/compiling/cli-reference.md
  - src/codegen/mod.rs
  - src/codegen_support/cdylib/lifecycle.rs
  - src/codegen_support/emit.rs
  - src/codegen_support/runtime_features.rs
  - src/linker/bridges.rs
  - tests/cdylib_tests.rs
  - tests/cli_tests.rs
---

## Decided
- `--with-host-abi` is a BRIDGES entry (lib elephc_host_abi_runtime, whole_archive). force_runtime_features_for_flag sets RuntimeFeatures::host_abi (cache bit 22).
- Emitter carries host_abi; elephc_init calls elephc_host_abi_bootstrap after startup checks. install_hooks is idempotent for the same hook version, so repeated elephc_init keeps live handles.
- E2E: compile auth.php with --emit cdylib --with-host-abi, link the dylib from a Rust host with rpath, call elephc_init then elephc_string_new/view/retain/release on a binary string.
- Beads .4 bridge wiring delivered; arrays and v4 header/module next.

## Tried and ruled out
- Resetting the bridge state on every elephc_init: it invalidates every host value; install_hooks now returns OK and keeps the table for the same version.
- Requiring a v4 header for the first E2E: the v3 header does not declare the value API, so the test host declares the externs directly; --emit-abi 4 will generate the header/module later.
- Calling the bootstrap with target.extern_symbol: the runtime bootstrap is an internal label; use the raw label. The bridge install symbol is external and keeps the underscore prefix.

## Watch out
- A staticlib host must link libelephc_host_abi_runtime.a itself; a cdylib bundles it.
- The hook table is 80 bytes: version/reserved at 0, then 9 function pointers at 8..72.
- The bootstrap status is currently overwritten by STATUS_OK in elephc_init; the table is static and version-checked, so failure is a programming error. Revisit if dynamic tables land.

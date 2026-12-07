---
title: "Host ABI v4: quote/syn Rust generation and --emit-abi 4"
author: Guillaume
date: 2026-12-07
branch: feat/host-abi-rust-bindings
touches:
  - ".plans/host-abi-v4.md"
  - Cargo.lock
  - Cargo.toml
  - docs/beyond-php/cdylib.md
  - docs/beyond-php/rust-host.md
  - docs/compiling/cli-reference.md
  - src/cli.rs
  - src/cli/tests.rs
  - src/codegen/mod.rs
  - src/codegen_support/cdylib/lifecycle.rs
---

## Decided
- Generated Rust is built with quote! token streams, parsed by syn::File and formatted by prettyplease. No writeln! and no replace-composition remain in the Rust generator.
- --emit-abi 4 sets RuntimeFeatures::v4_abi and host_abi, auto-links the host ABI bridge, returns ABI 4 from elephc_abi_version, and emits elephc_abi_layout_hash/feature_flags/context_default plus the v4 header and module.
- Export prototypes in the v4 header/module remain the scalar/string v3 shape; the value API is additive until v4 handles cross the export boundary.
- Beads .7 is in progress; arrays (.4) remain.

## Tried and ruled out
- Composition by replacing strings from the v3 module: removed with the typed token generator.
- A custom Rust AST: quote/syn already exist in the lockfile and give the real AST plus pretty formatting.
- Adding v4 lifecycle symbols only to exports::lifecycle_symbols: the linker visibility allowlist in codegen/mod.rs is separate and must list them too.

## Watch out
- Use Literal::*_unsuffixed for constants; suffixed literals still compile but hurt the generated style and tests.
- prettyplease formats long signatures; assert structural substrings rather than exact one-line prototypes.
- elephc_context_default returns the bootstrap code address as an opaque token; the bridge ignores the context in v4.0.
- The C header remains a string renderer; it is small and separate from the Rust AST path.

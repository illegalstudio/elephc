# Linking PHP into a Rust program at build time

This example compiles `php/pricing.php` into a static library from its `build.rs`, with the
`elephc` crate as a build dependency, and calls the exported PHP function from Rust:

1. `build.rs` builds `libpricing.a` and its header `libpricing.h` into `OUT_DIR` and tells Cargo
   to link the archive;
2. `src/main.rs` declares the exported function as `extern "C"`, starts the PHP runtime with
   `elephc_init()`, calls it, and stops the runtime with `elephc_shutdown()`.

The program does not depend on `elephc` at run time: only the compiled PHP is linked in.

## Build and run

From this directory:

```bash
cargo run
```

Expected output:

```text
1000 cents + 22% = 1220 cents
1999 cents + 22% = 2439 cents
250 cents + 22% = 305 cents
```

A PHP file that uses a bridge (PDO, cURL, hashing...) also needs that bridge linked: with a
released compiler, `Compiler::fetch_bridges()` returns the directory of the release's bridge
archives for `cargo:rustc-link-search`. See `docs/compiling/rust-library.md`.

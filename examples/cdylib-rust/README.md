# `--emit staticlib` from Rust

This example compiles four `#[Export]` PHP functions into a native static
library, generates a Rust bindings module beside it, and links both into a
normal Rust binary.

## Build and run

```bash
./run.sh
```

`run.sh` builds the compiler if needed, compiles `auth.php` with
`--emit staticlib`, then runs `cargo run`. Compilation produces:

- `libauth.a` — the archive, including the elephc runtime object;
- `libauth.h` — the C header;
- `libauth.rs` — the generated Rust module.

Expected output:

```text
elephc cdylib-rust demo OK: scalar ABI + binary string roundtrip + recoverable error
```

## How the integration works

`build.rs` points Cargo at this directory and links the archive:

```rust
println!("cargo:rustc-link-search=native={manifest}");
println!("cargo:rustc-link-lib=static=auth");
```

`src/main.rs` imports the generated module:

```rust
#[path = "../libauth.rs"]
mod auth;
```

The generated module exposes a `Runtime` guard plus one typed wrapper per
export. Wrappers return `Result`:

```rust
let runtime = auth::Runtime::init()?;
let sum = auth::add_i64(&runtime, 40, 2)?;
let bytes = auth::roundtrip(&runtime, b"A\0B")?;
```

`Runtime::init()` checks `elephc_abi_version()` against the bindings' ABI
version and calls `elephc_init()`. The guard is `!Send`/`!Sync` on purpose: ABI
v3 is single-threaded. Dropping the last guard calls `elephc_shutdown()`.

## What the demo covers

- Stable scalar signatures with a `Result` wrapper.
- Binary-safe `string` parameters and owned string results: the wrapper copies
  the bytes and releases the library allocation with `elephc_free`.
- A PHP exception reported as `STATUS_PHP_EXCEPTION` with the boundary
  diagnostic, followed by a successful call in the same process.
- A non-exported helper (`token_min_length`) that remains internal.

## Current limits

- ABI v3 exposes only `int`, `float`, `bool`, `string` and `void`. Arrays,
  objects, callables, nullable, variadic and by-reference exports are rejected
  at compile time.
- The ABI is single-threaded. A multi-threaded host needs one process or a
  mutex around the runtime for now; contexts are tracked in the host ABI v4
  work.
- A static library is not a dependency bundle: bridges and managed native
  packages used by the PHP program must be linked by the host after the
  archive. A cdylib resolves them itself.

## Shared library variant

For `--emit cdylib`, link the dylib and add a runtime search path:

```rust
println!("cargo:rustc-link-lib=dylib=auth");
println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path"); // macOS
// println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");  // Linux
```

On macOS, `ld64` prefers `libauth.dylib` over `libauth.a` when both sit in the
same search directory, even with `static=auth`. Keep the two builds in separate
directories or pass the archive path explicitly.

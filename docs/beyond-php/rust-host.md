---
title: "Rust Host (staticlib)"
description: "Link an elephc static library into a Rust binary through the generated lib<stem>.rs bindings."
sidebar:
  order: 14
---

`--emit staticlib` and `--emit cdylib` write a Rust bindings module next to the
C header: `lib<stem>.rs`. It wraps every `#[Export]` function in a typed,
memory-safe API, so a Rust host imports the module instead of redeclaring the C
ABI by hand.

```bash
elephc build --emit staticlib auth.php
# auth.php -> libauth.a, libauth.h, libauth.rs
```

The generated module targets the v3 ABI: `int`, `float`, `bool`, `string` and
`void` exports, on a single thread. Arrays, objects, callables, nullable,
variadic and by-reference exports are rejected at compile time; the context-based
rich-value ABI is tracked separately.

## Linking from Cargo

`build.rs` points Cargo at the directory that holds the archive and its module:

```rust
fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-search=native={manifest}");
    println!("cargo:rustc-link-lib=static=auth");
    println!("cargo:rerun-if-changed=libauth.a");
    println!("cargo:rerun-if-changed=libauth.rs");

    // Linux and Android need libm explicitly; Darwin's libSystem carries it.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        println!("cargo:rustc-link-lib=dylib=m");
    }
}
```

Import the module from your crate:

```rust
#[path = "../libauth.rs"]
mod auth;
```

The generated file is self-contained: it depends only on `std` and deliberately
does not emit `#[link]`, so the host chooses static or dynamic linking.

## The generated API

```rust
let runtime = auth::Runtime::init()?;
let sum = auth::add_i64(&runtime, 40, 2)?;
let bytes = auth::roundtrip(&runtime, b"A\0B")?;
```

- `Runtime::init()` checks `elephc_abi_version()` against the bindings' ABI
  version and calls `elephc_init()`. The guard is `!Send`/`!Sync` because ABI v3
  is single-threaded, and dropping the last guard calls `elephc_shutdown()`.
- Scalar wrappers return `Result<i64, Error>`, `Result<f64, Error>`,
  `Result<bool, Error>` or `Result<(), Error>`. They check
  `elephc_last_status()` after the call, so a recovered failure is an `Err`
  instead of a zero that looks like a legitimate result.
- String parameters are `&[u8]` and string results are `Vec<u8>`. PHP strings
  are bytes, not UTF-8: embedded NUL and non-UTF-8 data round-trip unchanged.
- `Error` exposes `status` and a copied `message`. The message is read before
  the next exported call invalidates the borrowed C pointer.

## Ownership and threads

A successful string result is copied into a `Vec<u8>` and the library allocation
is released with `elephc_free()` before the wrapper returns. The host owns the
`Vec` and nothing else.

`Runtime` cannot be sent to another thread. A host that needs concurrency must
use one process per runtime, or serialize calls behind a mutex. Per-context
isolation is the subject of the host ABI v4 work; v3 makes no thread-safety
promise.

## Static or shared

`--emit staticlib` links the archive into the Rust binary. Bridges and managed
native packages used by the PHP program must be linked after the archive; a
static library is not a dependency bundle.

`--emit cdylib` resolves its dependencies itself, but the loader must find the
shared library at run time:

```rust
println!("cargo:rustc-link-lib=dylib=auth");
println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path"); // macOS
// println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");  // Linux
```

On macOS, `ld64` prefers `libauth.dylib` over `libauth.a` when both sit in the
same search directory, even with `static=auth`. Keep the two build forms in
separate directories or pass the archive path explicitly.

## ABI v4 values

Building with `--emit-abi 4` generates the v4 module beside the v3 export
wrappers. `Runtime::init()` checks that the library reports ABI 4, and the
module exposes the frozen value surface:

```rust
let runtime = auth::Runtime::init()?;
let context = auth::default_context();
let value = auth::string_new(context, b"A\0B")?;
assert_eq!(auth::string_view(context, &value)?, b"A\0B");
auth::value_retain(context, &value)?;
auth::value_release(context, &value)?;
```

`Value` is the 16-byte `{handle, tag, flags}` struct, `Context` is opaque, and
`string_view` copies the borrowed bytes into a `Vec<u8>`. `value_release` runs
the PHP-side release; call it once per owned handle. The export wrappers keep
their scalar/string shape until v4 handles cross the export boundary.

## Current limits

- One Elephc static library per final binary. Multiple PHP modules should be
  built as multiple cdylibs.
- ABI v3 is single-threaded and exposes no per-host runtime context.
- Arrays, objects, callables, references, resources, nullable and variadic
  values are not public ABI yet.
- `exit`/`die` and paths that cannot prove process termination unreachable are
  rejected when reachable from an export, including through destructors.

See [`examples/cdylib-rust/`](https://github.com/illegalstudio/elephc/tree/main/examples/cdylib-rust)
for a complete host, and [Shared Libraries (cdylib)](cdylib.md) for the ABI
details and the C view of the same contract.

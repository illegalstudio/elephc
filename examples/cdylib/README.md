# `--emit cdylib` end-to-end demo

This example compiles four `#[Export]` PHP functions into a shared library,
then loads it from a normal C host. The host includes Elephc's generated header
and exercises recoverable scalar calls plus the binary-safe owned-string ABI.

## Build and run

Linux:

```bash
cargo run -- build --emit cdylib examples/cdylib/auth.php
cc -o examples/cdylib/host examples/cdylib/host.c -ldl
./examples/cdylib/host examples/cdylib/libauth.so
```

macOS:

```bash
cargo run -- build --emit cdylib examples/cdylib/auth.php
cc -o examples/cdylib/host examples/cdylib/host.c
./examples/cdylib/host examples/cdylib/libauth.dylib
```

Compilation produces both the library and `examples/cdylib/libauth.h`.

Expected output:

```text
elephc cdylib demo OK: recoverable scalar ABI + binary string roundtrip
```

## What the demo covers

- Conventional `lib<stem>.{so,dylib}` output and a deterministic
  `lib<stem>.h` header.
- Stable C-safe naming for namespaced exports (`Demo\add` becomes `Demo_add`),
  with compile-time collision detection.
- `dlopen`/`dlsym` access to the ABI version, lifecycle, diagnostic, allocation,
  and declared export symbols.
- Stable scalar C signatures with failure status queried through
  `elephc_last_status()`.
- A binary-safe `string -> string` call containing an embedded NUL byte.
- Caller ownership of successful string results through `elephc_free`, including
  safe `elephc_free(NULL)` behavior.
- A PHP exception reported as `ELEPHC_STATUS_PHP_EXCEPTION`, followed by a
  successful call in the same host process and a cleared last-error state.

The example works on macOS aarch64, Linux aarch64, and Linux x86_64. Internal
compiler/runtime symbols are private on Mach-O and ELF; the public symbol table
contains only documented Elephc boundary symbols and `#[Export]` functions.

## Current limits

- String returns use the status plus caller-owned output signature. Every fixed
  parameter list made from supported scalar and string types can return
  `string`; see [the ABI section](../../docs/beyond-php/cdylib.md) for the exact
  prototype.
- Array, object, callable, nullable, variadic, and by-reference export values are
  not supported.
- The cdylib ABI is single-threaded. It does not recover from hardware faults
  or memory corruption.
- `exit`/`die`, fatal EIR/runtime paths, `eval`, dynamic construction, foreign
  calls, and call paths whose dispatch prevents proving process termination
  unreachable are rejected for every export.
- A generated Rust module (`libauth.rs`) is written next to the header for Rust
  hosts; it is not required by the C example.

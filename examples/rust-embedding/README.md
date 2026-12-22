# Compiling PHP from a Rust program

This example is a standalone Rust program that uses the `elephc` crate as a library. It:

1. type-checks a broken program held in memory and prints the error the compiler returns;
2. builds an executable from in-memory PHP code, runs it, and prints its output;
3. builds a static library and its C header from `php/greet.php`.

The compiler prints nothing itself: every warning, note and error comes back as a value.

## Build and run

From this directory:

```bash
cargo run
```

The outputs are written to `out/`. Expected output (paths shortened):

```text
toolchain for linux-x86_64: ready = true
check reported Source at line Some(3): Expected ';'
.../out/square printed: square(12) = 144
static library .../out/libgreet.a with header .../out/libgreet.h
```

On Linux the system linker also reports its usual notes about static name resolution
(`getaddrinfo`, `gethostbyname`); the example prints them as `compiler said:` warnings, since the
library returns the tools' output instead of writing it to the terminal.

The example has its own `[workspace]` table, so building it does not build the compiler's
workspace members. See [Using elephc from Rust](../../docs/compiling/rust-library.md) for the
API reference.

//! Purpose:
//! Calls a PHP function compiled into this program by `build.rs`, through the C ABI of an elephc
//! static library.
//!
//! Called from:
//! - `cargo run` inside `examples/rust-embedding-staticlib`.
//!
//! Key details:
//! - The declarations mirror the generated `libpricing.h` (in `OUT_DIR`): PHP `int` is `int64_t`.
//! - `elephc_init()` sets up the PHP runtime before the first call and `elephc_shutdown()` releases
//!   it; both are part of every elephc library.

use std::process::ExitCode;

extern "C" {
    fn elephc_init() -> i32;
    fn elephc_shutdown();
    fn price_with_tax(cents: i64, rate_percent: i64) -> i64;
}

/// Prices a few amounts with the PHP function and prints them.
fn main() -> ExitCode {
    // SAFETY: the runtime is initialized once, used from this thread only, then shut down.
    unsafe {
        if elephc_init() != 0 {
            eprintln!("the PHP runtime did not start");
            return ExitCode::FAILURE;
        }
        for cents in [1000, 1999, 250] {
            let total = price_with_tax(cents, 22);
            println!("{cents} cents + 22% = {total} cents");
        }
        elephc_shutdown();
    }
    ExitCode::SUCCESS
}

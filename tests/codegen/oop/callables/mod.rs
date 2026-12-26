//! Purpose:
//! Groups the object-oriented PHP callables integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for functions and builtins, methods, runtime receiver
//!   dispatch (first-class callables and array builtin callbacks), variadics.

use super::*;

mod array_callback_method_selection;
mod functions_and_builtins;
mod methods;
mod receiver_dispatch;
mod variadics;

//! Purpose:
//! Provides the binary entry point for the compiler and native dependency commands.
//! Hands the process arguments to the library's command dispatch.
//!
//! Called from:
//! - The operating system when running the `elephc` executable.
//!
//! Key details:
//! - Declares no modules: the compiler lives in the `elephc` library, so the binary
//!   is only linked, never a second compilation of the module tree.

/// Entry point for the `elephc` binary.
///
/// Runs [`elephc::entry::run`] on the stack established by
/// [`elephc::compiler_stack::with_compiler_stack`].
fn main() {
    // Extracted crates read hook slots installed here; some entry points (e.g.
    // the REPL session host) reach them before the builtin registry's lazy init.
    elephc::prelude_hooks::install_prelude_hooks();
    elephc::compiler_stack::with_compiler_stack(elephc::entry::run)
}

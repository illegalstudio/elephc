//! Purpose:
//! Home of the PHP `set_include_path` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Moves the `include_path` runtime global and returns the previous value. A path with a NUL
//!   byte throws php-src's `ValueError`; an empty one is refused with `false`, as the
//!   directive's `OnUpdateStringUnempty` handler does. elephc resolves includes at build time
//!   and file functions ignore `use_include_path`, so the value is reported, not searched.

builtin! {
    contract: "set_include_path",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::SetIncludePath),
}

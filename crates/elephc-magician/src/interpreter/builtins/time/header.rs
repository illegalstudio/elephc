//! Purpose:
//! Joins Magician to the shared runtime builtin contract for `header`.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` inventory assembly.
//!
//! Key details:
//! - The call edits the response the compiled `header()` edits, through
//!   `RuntimeBuiltinId::Header`. No Magician algorithm lives here.

eval_builtin! {
    contract: "header",
    area: Time,
    direct: none,
    values: none,
}

//! Purpose:
//! Joins Magician to the shared runtime builtin contract for `http_response_code`.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` inventory assembly.
//!
//! Key details:
//! - The call reads or sets the status the compiled function sees, through
//!   `RuntimeBuiltinId::HttpResponseCode`. No Magician algorithm lives here.

eval_builtin! {
    contract: "http_response_code",
    area: Time,
    direct: none,
    values: none,
}

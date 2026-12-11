//! Purpose:
//! Declares the eval binding for `readline_on_new_line`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_on_new_line", area: Readline, direct: Readline, values: Readline }

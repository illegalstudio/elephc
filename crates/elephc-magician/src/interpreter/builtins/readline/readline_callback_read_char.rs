//! Purpose:
//! Declares the eval binding for `readline_callback_read_char`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_callback_read_char", area: Readline, direct: Readline, values: Readline }

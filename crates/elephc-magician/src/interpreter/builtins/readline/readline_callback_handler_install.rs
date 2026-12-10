//! Purpose:
//! Declares the eval binding for `readline_callback_handler_install`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_callback_handler_install", area: Readline, direct: Readline, values: Readline }

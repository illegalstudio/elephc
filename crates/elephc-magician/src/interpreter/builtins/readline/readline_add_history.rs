//! Purpose:
//! Declares the eval binding for `readline_add_history`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_add_history", area: Readline, direct: Readline, values: Readline }

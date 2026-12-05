//! Purpose:
//! Declares the eval binding for `readline_completion_function`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_completion_function", area: Readline, direct: Readline, values: Readline }

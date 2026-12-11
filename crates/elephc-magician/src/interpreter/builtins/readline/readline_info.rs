//! Purpose:
//! Declares the eval binding for `readline_info`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude.

eval_builtin! { contract: "readline_info", area: Readline, direct: Readline, values: Readline }

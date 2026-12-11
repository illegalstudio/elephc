//! Purpose:
//! Declares the eval binding for `readline`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled readline prelude, or reads a plain line from
//!   stdin when the host did not link the bridge.

eval_builtin! { contract: "readline", area: Readline, direct: Readline, values: Readline }

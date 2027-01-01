//! Purpose:
//! Declares the Magician binding for `libxml_set_streams_context`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Execution forwards to the compiled xml prelude through the shared xml dispatcher, so
//!   eval code and compiled code share one libxml state.

eval_builtin! { contract: "libxml_set_streams_context", area: Xml, direct: Xml, values: Xml }

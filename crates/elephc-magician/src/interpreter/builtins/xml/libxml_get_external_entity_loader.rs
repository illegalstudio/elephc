//! Purpose:
//! Declares the Magician binding for `libxml_get_external_entity_loader`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Execution forwards to the compiled xml prelude through the shared xml dispatcher, so
//!   eval code and compiled code share one libxml state.

eval_builtin! { contract: "libxml_get_external_entity_loader", area: Xml, direct: Xml, values: Xml }

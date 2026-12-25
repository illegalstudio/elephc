//! Purpose:
//! Declares the shared native-prelude eval binding for `Dom\import_simplexml`.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - Evaluation forwards to the host's compiled DOM/SimpleXML declarations.

eval_builtin! { contract: "dom\\import_simplexml", area: Xml, direct: Xml, values: Xml }

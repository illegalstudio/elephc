//! Purpose:
//! Declares the eval binding for `ftp_get_option`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled ftp prelude.

eval_builtin! { contract: "ftp_get_option", area: Ftp, direct: Ftp, values: Ftp }

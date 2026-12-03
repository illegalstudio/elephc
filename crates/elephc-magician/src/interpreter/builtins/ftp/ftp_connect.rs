//! Purpose:
//! Declares the eval binding for `ftp_connect`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled ftp prelude.

eval_builtin! { contract: "ftp_connect", area: Ftp, direct: Ftp, values: Ftp }

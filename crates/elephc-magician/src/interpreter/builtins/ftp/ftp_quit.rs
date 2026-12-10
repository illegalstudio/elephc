//! Purpose:
//! Declares the eval binding for `ftp_quit`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled ftp prelude.

eval_builtin! { contract: "ftp_quit", area: Ftp, direct: Ftp, values: Ftp }

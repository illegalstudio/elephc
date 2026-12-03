//! Purpose:
//! Declares the eval binding for `ftp_close`.
//!
//! Called from:
//! - The declarative eval registry.
//!
//! Key details:
//! - Execution forwards to the host's compiled ftp prelude.

eval_builtin! { contract: "ftp_close", area: Ftp, direct: Ftp, values: Ftp }

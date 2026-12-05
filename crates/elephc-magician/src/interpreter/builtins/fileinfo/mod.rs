//! Purpose:
//! Forwards eval fileinfo calls to the host's compiled PHP declarations.
//!
//! Called from:
//! - Eval source-call dispatch and declarative builtin hooks.
//!
//! Key details:
//! - No native dependency is linked into Magician itself.
//! - Named arguments bind against the host signature; missing capabilities raise Error.

mod finfo_buffer;
mod finfo_close;
mod finfo_file;
mod finfo_open;
mod finfo_set_flags;
mod mime_content_type;

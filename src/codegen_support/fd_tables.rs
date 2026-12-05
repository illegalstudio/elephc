//! Purpose:
//! Re-exports Memoir's growable per-descriptor storage protocol for compiler call sites.
//!
//! Called from:
//! - Runtime I/O emitters, stream-filter emitters, EIR I/O lowering and web request reset.
//!
//! Key details:
//! - Physical table geometry, growth, clearing and data emission are owned by Memoir.

pub(crate) use elephc_memoir::buffers::fd_tables::*;

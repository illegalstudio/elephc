//! Purpose:
//! Shared stream-filter helper emitters used by active EIR lowering.
//! Owns libz, bzip2, and iconv attachment helpers that publish per-program runtime hooks.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io` for EIR stream builtins.
//!
//! Key details:
//! - Helpers must keep optional native library references in user assembly so
//!   programs that do not use those filters do not link unused bridge symbols.

pub mod bzip2;
pub mod catalog;
pub mod compress_bzip2_stream;
pub mod iconv;
pub mod iconv_write;
pub mod inflate;
pub mod zlib;

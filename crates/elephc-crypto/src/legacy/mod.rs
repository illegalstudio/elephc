//! Purpose:
//! Incremental HAVAL, Tiger and Snefru contexts vendored from `allthehashes` 0.1.3
//! (MIT OR Apache-2.0), which only offers one-shot digests for them.
//!
//! Called from:
//! - `crate::algos`, which wraps each context in a `HashState`.
//!
//! Key details:
//! - Each context buffers at most one block, so hashing is constant-memory in the input.
//! - Contexts are `Clone`, backing `hash_copy`.

pub mod haval;
pub mod snefru;
mod snefru_tables;
pub mod tiger;

//! Purpose:
//! Verifies how static descriptor entries own the string their implementation returns.
//!
//! Called from:
//! - `cargo test` unit tests of the descriptor entry emitter.
//!
//! Key details:
//! - Only a compiled PHP method publishes the return ownership marker; every other
//!   implementation, such as a native static intrinsic, has its string persisted.

use super::*;
use crate::platform::Target;

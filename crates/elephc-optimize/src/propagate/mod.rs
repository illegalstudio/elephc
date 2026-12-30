//! Purpose:
//! Runs constant propagation across statements and control-flow joins: scalar
//! facts plus array-literal facts for heap-backed locals (COW value-semantics
//! snapshots). Coordinates expression substitution, targeted write
//! invalidation, branch simulation, and statement environment tracking.
//!
//! Called from:
//! - `crate::propagate_constants()`
//!
//! Key details:
//! - Environments merge conservatively across branches, loops, try/catch/finally, and unknown writes.

#[allow(unused_imports)]

#[allow(unused_imports)]

use super::*;

mod expr;
mod invalidation;
mod signatures;
mod simulate;
mod stmt;
mod writes;

pub use expr::*;
pub use invalidation::*;
pub use signatures::*;
pub use simulate::*;
pub use stmt::*;
pub use writes::*;

//! Purpose:
//! Regression tests for optimizer propagate behavior over parser AST fixtures.
//! Documents the pass contracts that must survive control-flow, effect, and scalar rewrites.
//!
//! Called from:
//! - `crate::tests` through Rust's test harness
//!
//! Key details:
//! - Fixtures are intentionally small and structural; expected AST equality captures observable optimizer semantics.

#[allow(unused_imports)]

#[allow(unused_imports)]

use super::*;

mod straight_line;
mod control_paths;
mod collections;
mod loops;
mod signatures;
mod targeted_invalidation;
mod volatility;

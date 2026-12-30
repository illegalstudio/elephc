//! Purpose:
//! Regression tests for optimizer dce guards behavior over parser AST fixtures.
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

mod outer_guards;
mod excluded_guards;
mod composite_guards;
mod float_guards;
mod range_guards;
mod relational_guards;
mod loop_guards;
mod foreach_guards;

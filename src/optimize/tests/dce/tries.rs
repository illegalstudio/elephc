//! Purpose:
//! Regression tests for optimizer dce tries behavior over parser AST fixtures.
//! Documents the pass contracts that must survive control-flow, effect, and scalar rewrites.
//!
//! Called from:
//! - `crate::optimize::tests` through Rust's test harness
//!
//! Key details:
//! - Fixtures are intentionally small and structural; expected AST equality captures observable optimizer semantics.

use super::*;

mod try_pruning;
mod catch_pruning;
mod destructor_catches;
mod finally_paths;
mod iterator_catches;
mod tail_paths;
mod default_prefix_catches;
mod reference_constraint_catches;
mod comparator_catches;
mod numeric_local_catches;
mod scalar_guard_catches;
mod visibility_catches;

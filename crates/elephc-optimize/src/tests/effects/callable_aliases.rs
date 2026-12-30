//! Purpose:
//! Regression tests for optimizer effects callable_aliases behavior over parser AST fixtures.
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

// Tests that local variable aliases of closures are tracked through assignment chains.
mod tracking;
// Tests that callable aliases are merged across control-flow paths (if/try/switch).
mod path_merges;

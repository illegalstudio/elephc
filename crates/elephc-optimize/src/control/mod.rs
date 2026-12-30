//! Purpose:
//! Groups optimizer control-flow normalization, pruning, CFG, and DCE helpers.
//! Provides shared utilities for paths, switches, if-chains, and terminal-flow reasoning.
//!
//! Called from:
//! - `crate`
//!
//! Key details:
//! - Control rewrites must preserve PHP evaluation order, fallthrough, break/continue depth, and finally semantics.

#[allow(unused_imports)]

#[allow(unused_imports)]

use super::*;

// Shadows the glob-imported `crate::binding_decisions` (the thread-local decision SETS)
// with the control-flow walker that answers "does this subtree carry one of those decisions?".
// Both DCE tail-sinking and the single-case switch rewrite clone AST nodes, so both ask it.
mod binding_decisions;
mod common;
mod cfg;
mod dce;
pub mod fold;
mod if_chain;
mod loops;
mod path;
mod prune;
pub mod switch;
mod terminators;
mod unroll_foreach;

pub use binding_decisions::{
    expr_carries_local_binding_decision, stmt_boxes_a_local_on_one_path,
    stmts_carry_local_binding_decision, stmts_carry_nullable_property_read,
};
pub use common::*;
pub use cfg::*;
pub use dce::*;
pub use fold::*;
pub use if_chain::*;
pub use loops::*;
pub use path::*;
pub use prune::*;
pub use switch::*;
pub use terminators::*;

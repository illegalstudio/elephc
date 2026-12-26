//! Purpose:
//! Prunes constant control-flow structures before broader normalization and DCE.
//! Dispatches expression and statement pruning for ifs, loops, switches, and empty effect-only shells.
//!
//! Called from:
//! - `crate::optimize::prune_constant_control_flow()`
//!
//! Key details:
//! - Pruning must retain condition/subject evaluation when expressions can have PHP-visible effects.

mod expr;
mod loop_exit;
mod statements;

pub(crate) use expr::{callable_target_effect, prune_expr};
pub(crate) use loop_exit::block_contains_loop_exit;
#[cfg(test)]
pub(crate) use expr::expr_has_side_effects;
pub(crate) use statements::{prune_block, prune_stmt};
pub(in crate::optimize) use statements::restore_declaration_attributes;

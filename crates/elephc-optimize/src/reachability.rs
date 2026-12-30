//! Purpose:
//! Coordinates conservative whole-program declaration reachability after AST DCE.
//! Owns the public pruning options and the AST/metadata reconciliation boundary.
//!
//! Called from:
//! - `crate::pipeline::compile()` and codegen fixture pipelines before EIR lowering.
//!
//! Key details:
//! - The pass removes declarations only after a fixed-point reachability proof.
//! - The AST and `CheckResult` are pruned together so lowering cannot resurrect dead methods.


use elephc_chopper::syntax::parser::ast::Program;
use elephc_core::check_result::CheckResult;

pub mod graph;
pub use elephc_core::prelude_inventory as inventory;
mod prune;
mod reconcile;
pub mod usage;

pub use inventory::PreludeInventory;

pub use elephc_core::prelude_inventory::PruneOptions;

/// Removes unreachable declarations and reconciles all checker metadata consumed by EIR lowering.
pub fn prune_unreachable_declarations(
    program: Program,
    check_result: &mut CheckResult,
    options: PruneOptions<'_>,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        prune_on_compiler_stack(program, check_result, options)
    })
}

/// The pruning body, running on the stack its entry point established.
fn prune_on_compiler_stack(
    program: Program,
    check_result: &mut CheckResult,
    options: PruneOptions<'_>,
) -> Program {
    let original_builtin_libraries = reconcile::BuiltinLibraries::scan(&program);
    let reachability = graph::compute(&program, check_result, &options);
    let declaration_index = graph::DeclarationIndex::build(&program, check_result);
    let program = prune::program(program, &reachability);
    let remaining_builtin_libraries = reconcile::BuiltinLibraries::scan(&program);
    reconcile::check_result(
        check_result,
        &reachability,
        &declaration_index,
        &original_builtin_libraries,
        &remaining_builtin_libraries,
    );
    program
}


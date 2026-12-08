//! Purpose:
//! Scanner-only stub-analysis prepass: clears bodies of provably unused closures and drops
//! parameter defaults every reachable call supplies before the stub sweep inspects the AST.
//!
//! Called from:
//! - `crate::scanner::findings::refresh_stub_findings` after dead-declaration stripping.
//!
//! Key details:
//! - Only unreferenced local closure variables in a scope without dynamic reflection/eval are
//!   cleared; an escaping or invoked closure keeps its body for conservative stub analysis.
//! - Defaults are removed only when at least one call exists, every call supplies that
//!   positional/named parameter, and no dynamic call or spread hides the call shape.
//! - The two walks live in sibling submodules (`closures`, `supplied_defaults`) so each file
//!   owns one concern.

mod closures;
mod supplied_defaults;

use crate::parser::ast::Stmt;

/// Runs both scanner stub-prep rules over a pruned program copy.
pub(crate) fn prepare_stub_program(program: &mut [Stmt]) {
    closures::strip_unused_closures(program);
    let sites = supplied_defaults::collect_call_sites(program);
    if !sites.dynamic {
        supplied_defaults::clear_supplied_defaults(program, &sites);
    }
}

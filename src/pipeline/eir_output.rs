//! Purpose:
//! Produces textual EIR for the compiler's `--emit-ir` terminal path.
//!
//! Called from:
//! - `crate::pipeline::compile()` after AST optimization and type checking.
//!
//! Key details:
//! - The requested EIR optimization setting is applied before printing.
//! - Exported code receives the output kind's call-graph safety validation, as in final emission.

use std::collections::HashMap;

use super::*;

/// Lowers and optionally optimizes one checked program, and returns it as textual EIR.
pub(super) fn emit(
    ast: &parser::ast::Program,
    check_result: &types::CheckResult,
    target: Target,
    emit_kind: Emit,
    filename: &str,
    web: bool,
    ir_opt: bool,
    exported_functions: &HashMap<String, exports::ExportedFunction>,
    exported_classes: &[crate::phpext::classes::ExportedClass],
    included_files: &[opcache_prelude::ScriptEntry],
    timings: &mut CompileTimings,
) -> PipelineResult<String> {
    crate::progress::phase("ir-lower");
    let phase_started = Instant::now();
    let mut module = match ir_lower::lower_program_with_source_path_and_web(
        &ast,
        &check_result,
        target,
        Path::new(filename),
        web,
    ) {
        Ok(module) => module,
        Err(ir_lower::LoweringError::Unsupported(error)) => {
            // `--emit-ir` refuses the same shapes final emission refuses, with the same
            // source-level diagnostic, so the textual dump never shows placeholder EIR.
            return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
        }
        Err(err) => {
            return Err(PipelineFailure::message(
                FailureKind::Backend,
                format!("EIR lowering error: {}", err),
            ));
        }
    };
    module.included_files = included_files
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    crate::phpext::class_helpers::lower(&mut module, exported_classes);
    timings.record_since("ir-lower", phase_started);

    if !exported_functions.is_empty() {
        let validate = if emit_kind == Emit::Phpext {
            exports::validate_phpext_call_graph
        } else {
            exports::validate_cdylib_call_graph
        };
        if let Err(error) = validate(&module, exported_functions) {
            return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
        }
    }

    crate::progress::phase("ir-opt");
    let phase_started = Instant::now();
    if ir_opt && target.is_wasm() {
        ir_passes::optimize_module_for_wasm(&mut module);
    } else if ir_opt {
        ir_passes::optimize_module(&mut module);
    }
    // A throw for an array operand must be correct with and without the optimizer.
    ir_passes::guard_array_operator_operands(&mut module);
    timings.record_since("ir-opt", phase_started);

    crate::progress::phase("ir-print");
    let phase_started = Instant::now();
    let text = ir::print_module(&module);
    timings.record_since("ir-print", phase_started);
    crate::progress::clear();
    timings.report();
    Ok(text)
}

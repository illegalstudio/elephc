//! Purpose:
//! Emits textual EIR for the compiler's `--emit-ir` terminal path.
//!
//! Called from:
//! - `crate::pipeline::compile()` after shared lowering and source metadata binding.
//!
//! Key details:
//! - The requested EIR optimization setting is applied before printing.
//! - Exported code receives the output kind's call-graph safety validation, as in final emission.

use crate::fast_hash::FastMap as HashMap;

use super::*;

/// Optionally optimizes and prints the same prepared module used by native output.
pub(super) fn emit(
    mut module: ir::Module,
    emit_kind: Emit,
    filename: &str,
    ir_opt: bool,
    exported_functions: &HashMap<String, exports::ExportedFunction>,
    timings: &mut CompileTimings,
) {
    debug_assert!(module.source_catalog().is_some(), "textual EIR requires the prepared source catalog");
    if !exported_functions.is_empty() {
        let validate = if emit_kind == Emit::Phpext {
            exports::validate_phpext_call_graph
        } else {
            exports::validate_cdylib_call_graph
        };
        if let Err(error) = validate(&module, exported_functions) {
            crate::progress::clear();
            errors::report(&error.with_file(filename.to_string()));
            process::exit(1);
        }
    }

    crate::progress::phase("ir-opt");
    let phase_started = Instant::now();
    if ir_opt {
        ir_passes::optimize_module(&mut module);
    }
    timings.record_since("ir-opt", phase_started);
    crate::mem_stats::report_module("after ir-opt", &module);
    if crate::mem_stats::stop_before_print() {
        crate::progress::clear();
        timings.report();
        return;
    }

    crate::progress::phase("ir-print");
    let phase_started = Instant::now();
    // Streamed function by function: the whole text of a framework-scale module is gigabytes.
    let stdout = std::io::stdout();
    let mut sink = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let written = ir::write_module(&module, &mut sink).and_then(|()| std::io::Write::flush(&mut sink));
    timings.record_since("ir-print", phase_started);
    crate::progress::clear();
    timings.report();
    if let Err(error) = written {
        if error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("error: cannot write the EIR text: {error}");
            process::exit(1);
        }
    }
}

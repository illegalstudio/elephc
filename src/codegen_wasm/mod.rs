//! Purpose:
//! Active EIR → WebAssembly (`wasm32-wasi`) backend. Consumes the same EIR
//! `Module` the native backend consumes and emits a WebAssembly text module
//! (`.wat`); the pipeline then encodes that to a `.wasm` binary via the `wat`
//! crate, or packages it for NPM.
//!
//! Called from:
//! - `crate::pipeline::compile()` on the `target.is_wasm()` branch, in place of
//!   `crate::codegen` + the native assembler/linker.
//!
//! Key details:
//! - WebAssembly is a structured stack machine with linear memory; there are no
//!   machine registers and no register allocation. EIR SSA values map to typed
//!   WASM locals (`values`), and the arbitrary EIR control-flow graph is lowered
//!   to structured control flow via a br_table dispatch loop (`function`).
//!   Runtime helpers are emitted as WAT functions preserving the native memory
//!   layouts so semantics match the native targets.
//! - A pre-emission capability audit rejects unsupported EIR identities and
//!   shapes, then exact planning completes every fallible lowering step before
//!   artifact staging. Accepted plans cannot fail later with `Unsupported`.

mod append;
mod artifacts;
mod arrays;
mod arrays_ext;
mod arrays_parity;
pub(crate) mod bcmath;
mod builtins;
pub mod inventory;
mod callable_arrays;
mod calls;
mod classes;
mod capability;
mod clock;
mod closures;
mod files;
mod context;
mod diagnostics;
mod dirs;
mod float;
mod function;
mod gc;
mod generators;
mod handles;
mod hashes;
mod heap;
mod includes;
mod inet;
mod json;
mod inst;
mod inst_hash;
mod methods;
mod mixed;
mod mixed_numeric;
mod npm;
mod objects;
mod objvars;
mod output_buffer;
mod plan;
mod protoent;
mod refcount;
mod regex;
mod regex_vm;
mod refcell;
mod runtime;
mod scanf;
mod statics;
mod streamguard;
#[cfg(test)]
mod test_support;
mod streamtune;
mod tmpfiles;
mod strict;
mod symbols;
mod traps;
mod transfer;
mod zlib;
mod urls;
mod values;
mod wat;

#[cfg(test)]
mod transfer_tests;

use crate::codegen::Emit;
use crate::ir::Module;

// The artifact publish contract (assemble -> validate -> atomic write) is the
// single entry point the pipeline uses; the lower-level helpers stay internal to
// this module and are exercised by `artifacts::tests`.
pub use artifacts::{publish_wasm_artifacts, WasmPublishError};
// The file names an npm publication replaces, for the pipeline's input-protection check.
#[allow(unused_imports)] // only the binary's pipeline reads it; the library crate shares this file
pub(crate) use npm::PACKAGE_FILES;

/// An error raised while lowering EIR to WebAssembly.
#[derive(Debug)]
pub enum WasmError {
    /// An EIR construct (op, terminator, type, or feature) that the WebAssembly
    /// backend does not yet support. The string names the construct so the
    /// pipeline can surface a clean diagnostic instead of emitting a broken
    /// module or panicking.
    Unsupported(String),
    /// The backend constructed structurally conflicting WAT before assembly.
    InvalidModule(String),
}

impl std::fmt::Display for WasmError {
    /// Formats the error for the compiler's stderr diagnostic.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WasmError::Unsupported(what) if already_states_the_refusal(what) => {
                write!(f, "{what}")
            }
            WasmError::Unsupported(what) => {
                write!(f, "{} is not yet supported on the wasm32-wasi target", what)
            }
            WasmError::InvalidModule(what) => {
                write!(f, "invalid wasm32-wasi module: {what}")
            }
        }
    }
}

/// Whether an `Unsupported` message already says it is a refusal on this target.
///
/// The capability audit's aggregate lists one refusal per line, and many lowering messages name
/// the target or say "unsupported" themselves. Appending the generic suffix to those repeated it
/// ("... not yet supported on wasm32-wasi is not yet supported on the wasm32-wasi target"), or
/// tacked it onto the last line of a list as if only that line were refused.
fn already_states_the_refusal(what: &str) -> bool {
    what.starts_with("WASM capability audit found")
        || what.contains("wasm32-wasi")
        || what.contains("unsupported")
        || what.contains("not supported")
}

impl std::error::Error for WasmError {}

impl WasmError {
    /// Formats the error for the person who wrote the PHP.
    ///
    /// `Display` keeps the exact internal spellings (`Heap(Mixed)/Mixed`, `TaggedScalar`) that
    /// the backend's own tests and bug reports quote; this rewrites them into PHP type names
    /// and is what the compiler prints on stderr.
    pub fn user_message(&self) -> String {
        diagnostics::humanize_type_spellings(&self.to_string())
    }
}

/// Lowers a checked, optimized EIR `Module` to a WebAssembly text module (`.wat`).
///
/// `Executable` and `NpmPackage` both produce a WASI command module exporting
/// `_start` and `memory`. The returned string is valid WebAssembly text that the
/// pipeline encodes to `.wasm` with the `wat` crate.
///
/// The capability gate performs the exact lowering once and returns a private
/// plan that already owns the rendered WAT. This public boundary only consumes
/// that plan, so no unsupported construct can fail after capability acceptance.
///
/// The WASI command shape is the only one wired today; the CLI rejects WASM
/// `Cdylib` output before this function is called.
#[cfg_attr(not(test), allow(dead_code))]
pub fn generate(module: &Module, emit: Emit) -> Result<String, WasmError> {
    generate_with_options(module, emit, false)
}

/// Like `generate`, optionally running the guarded EIR optimizer subset.
///
/// The ORIGINAL module is audited first, so every capability refusal is preserved exactly. With
/// `ir_opt`, the original is only audited, which is where every capability refusal comes from; a
/// separate copy is then optimized, audited and planned, and that plan is what gets lowered.
/// Should the optimized copy be refused (an optimizer shape the audit does not support), the
/// original is planned instead, so its lowering is paid for only on that fallback.
pub fn generate_with_options(
    module: &Module,
    emit: Emit,
    ir_opt: bool,
) -> Result<String, WasmError> {
    if !module
        .functions
        .iter()
        .any(|function| function.flags.is_main)
    {
        return Err(WasmError::Unsupported(
            "public wasm32-wasi generation requires a main-bearing command module"
                .to_string(),
        ));
    }
    if !ir_opt {
        return generate_module(module, emit);
    }
    if module.functions.iter().any(is_property_init_thunk) {
        capability::audit_module(&without_property_init_thunks(module))?;
    } else {
        capability::audit_module(module)?;
    }
    let mut optimized = module.clone();
    crate::ir_passes::optimize_module_for_wasm(&mut optimized);
    match generate_module(&optimized, emit) {
        Ok(wat) => Ok(wat),
        Err(_) if std::env::var_os("ELEPHC_WASM_OPT_STRICT").is_none() => {
            generate_module(module, emit)
        }
        Err(err) => Err(err),
    }
}

/// Lowers command modules and private reactor-shaped test fixtures through the
/// same capability, rendering, trap-inventory, and Core-validation boundary.
fn generate_module(module: &Module, emit: Emit) -> Result<String, WasmError> {
    let pruned;
    let module = if module.functions.iter().any(is_property_init_thunk) {
        pruned = without_property_init_thunks(module);
        &pruned
    } else {
        module
    };
    let wat = capability::validate_module(module, emit)?.into_wat();
    traps::validate_unreachable_inventory(&wat).map_err(WasmError::InvalidModule)?;
    Ok(wat)
}

/// Whether `function` is a `_class_propinit_<id>` thunk.
///
/// The native backend lists these in `_class_propinit_ptrs` so a by-name allocation (`new $name`,
/// eval, reflection) can lay down a class's defaults. This target has no by-name allocation: it
/// constructs only classes known by id and writes their defaults inline in `object_new`. Nothing
/// here references a thunk, so auditing one would only refuse dead code.
fn is_property_init_thunk(function: &crate::ir::Function) -> bool {
    function.name.starts_with("_class_propinit_")
}

/// Returns `module` without its property-initializer thunks (see `is_property_init_thunk`).
fn without_property_init_thunks(module: &Module) -> Module {
    let mut pruned = module.clone();
    pruned.functions.retain(|function| !is_property_init_thunk(function));
    pruned
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! End-to-end tests for the complete wasm32-wasi backend boundary, including
    //! capability auditing, exact lowering plans, instruction and control-flow
    //! lowering, runtime integration, trap inventory, and Core validation.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - EIR is hand-built with `crate::ir::Builder` so tests can exercise exact
    //!   accepted and rejected shapes without depending on frontend lowering.
    //!   Generated WAT is type-validated with `wasmparser`, and command modules
    //!   are run under `wasmer` when it is available.

    use super::generate_module as generate;
    use super::symbols::user_function_symbol;
    use super::traps::{inventory_unreachable_sites, TrapClass};
    use crate::codegen::platform::Target;
    use crate::codegen::Emit;
    use crate::ir::{
        Builder, CmpPredicate, DataId, Function, FunctionParam, Immediate, IrHeapKind, IrType,
        LocalKind, LocalSlotId, MixedNumericOp, Module, Op, Ownership, RuntimeCallTarget,
        RuntimeFnId, Terminator, ValueId,
    };
    use crate::parser::ast::{Expr, ExprKind};
    use crate::span::Span;
    use crate::types::{ClassInfo, FunctionSig, InterfaceInfo, PhpType};
    use std::collections::{HashMap, HashSet};

    use std::sync::atomic::{AtomicU32, Ordering};

    /// Per-process sequence for unique temp directories (tests run in parallel).
    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    /// Returns a unique temp directory path so concurrent wasmer runs never collide.
    fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("elephc_wasm_{}_{}_{}", tag, std::process::id(), n))
    }

    /// Assembles WAT to a wasm binary and fully validates it, returning the bytes.
    ///
    /// Panics with the WAT text if assembly or validation fails, so a structural or
    /// typing defect in the dispatch-loop lowering is reported legibly.
    fn assemble_and_validate(wat: &str) -> Vec<u8> {
        let bytes = ::wat::parse_str(wat).unwrap_or_else(|e| panic!("WAT did not assemble: {e}\n{wat}"));
        wasmparser::validate(&bytes)
            .unwrap_or_else(|e| panic!("wasm did not validate: {e}\n{wat}"));
        bytes
    }

    /// Builds a `main` (is_main) function whose entry `CondBr`s on a block parameter
    /// into two empty blocks, each returning void. Exercises CondBr, the 3-block
    /// dispatch loop, and the main `proc_exit(0)` return.
    fn main_condbr_module() -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut b = Builder::new(&mut function);
            let entry = b.create_named_block("entry", vec![(IrType::I64, PhpType::Int)]);
            let then_b = b.create_named_block("then", Vec::new());
            let else_b = b.create_named_block("else", Vec::new());
            b.set_entry(entry);
            let cond = b.block_param(entry, 0);
            b.position_at_end(entry);
            b.terminate(Terminator::CondBr {
                cond,
                then_target: then_b,
                then_args: Vec::new(),
                else_target: else_b,
                else_args: Vec::new(),
            });
            b.position_at_end(then_b);
            b.terminate(Terminator::Return { value: None });
            b.position_at_end(else_b);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        module
    }

    /// Builds a non-main `int` function: `entry(x) -> br body(x); body(y) -> return y`.
    /// Exercises an unconditional `Br` with one argument (parallel-move
    /// materialization across two blocks) and a value `return`.
    fn br_with_args_module() -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("thread".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut function);
            let entry = b.create_named_block("entry", vec![(IrType::I64, PhpType::Int)]);
            let body = b.create_named_block("body", vec![(IrType::I64, PhpType::Int)]);
            b.set_entry(entry);
            let x = b.block_param(entry, 0);
            let y = b.block_param(body, 0);
            b.position_at_end(entry);
            b.terminate(Terminator::Br {
                target: body,
                args: vec![x],
            });
            b.position_at_end(body);
            b.terminate(Terminator::Return { value: Some(y) });
        }
        module.add_function(function);
        module
    }

    /// Builds a non-main `int` function whose entry `Switch`es a block-parameter
    /// scrutinee with one case and a default, both carrying a block argument.
    /// Exercises the Switch cascade and case/default argument materialization.
    fn switch_module() -> Module {
        use crate::ir::SwitchCase;
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("pick".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut function);
            let entry = b.create_named_block("entry", vec![(IrType::I64, PhpType::Int)]);
            let case_b = b.create_named_block("case", vec![(IrType::I64, PhpType::Int)]);
            let default_b = b.create_named_block("default", vec![(IrType::I64, PhpType::Int)]);
            b.set_entry(entry);
            let s = b.block_param(entry, 0);
            let cv = b.block_param(case_b, 0);
            let dv = b.block_param(default_b, 0);
            b.position_at_end(entry);
            b.terminate(Terminator::Switch {
                scrutinee: s,
                cases: vec![SwitchCase {
                    value: 1,
                    target: case_b,
                    args: vec![s],
                }],
                default: default_b,
                default_args: vec![s],
            });
            b.position_at_end(case_b);
            b.terminate(Terminator::Return { value: Some(cv) });
            b.position_at_end(default_b);
            b.terminate(Terminator::Return { value: Some(dv) });
        }
        module.add_function(function);
        module
    }

    /// Verifies a `main` with a CondBr lowers to a valid `_start` command module
    /// containing the dispatch loop and the WASI proc_exit return.
    #[test]
    fn main_condbr_lowers_to_valid_wasm() {
        let wat = generate(&main_condbr_module(), Emit::Executable).expect("main should lower");
        assert!(wat.contains("(func $_entry (export \"_start\")"), "{wat}");
        assert!(wat.contains("br_table"), "{wat}");
        assert!(wat.contains("call $wasi_proc_exit"), "{wat}");
        assemble_and_validate(&wat);
    }

    /// Verifies a production command module exposes a complete machine-readable
    /// trap inventory with no PHP-visible raw Core trap.
    #[test]
    fn main_command_has_a_complete_unreachable_inventory() {
        let wat = generate(&main_condbr_module(), Emit::Executable).expect("main should lower");
        let inventory =
            inventory_unreachable_sites(&wat).expect("every emitted trap must be classified");
        assert!(!inventory.is_empty(), "command runtime must inventory its traps");
        assert!(
            inventory
                .iter()
                .all(|entry| entry.class != TrapClass::PhpVisible),
            "{inventory:#?}"
        );
    }

    /// Verifies the public API cannot expose import-free reactor semantics that
    /// are explicitly outside the documented wasm32-wasi command target.
    #[test]
    fn public_generation_rejects_reactor_modules() {
        let error = super::generate(&br_with_args_module(), Emit::Executable)
            .expect_err("public generation must require a command entry");
        assert!(
            error
                .to_string()
                .contains("requires a main-bearing command module"),
            "{error}"
        );
    }

    /// Verifies an unconditional branch with a block argument validates (the
    /// parallel-move materialization and the i64 value `return` are well-typed).
    #[test]
    fn br_with_args_lowers_to_valid_wasm() {
        let wat = generate(&br_with_args_module(), Emit::Executable).expect("br fn should lower");
        assert!(wat.contains("(func $fn_u_thread"), "{wat}");
        assert!(wat.contains("(result i64)"), "{wat}");
        assert!(wat.contains("return"), "{wat}");
        assemble_and_validate(&wat);
    }

    /// Verifies a Switch terminator with case/default arguments validates.
    #[test]
    fn switch_lowers_to_valid_wasm() {
        let wat = generate(&switch_module(), Emit::Executable).expect("switch fn should lower");
        assert!(wat.contains("(func $fn_u_pick"), "{wat}");
        assert!(wat.contains("i64.eq"), "{wat}");
        assemble_and_validate(&wat);
    }

    /// Verifies an op that is not yet lowered (`VarDump`, a much later phase) is
    /// rejected with a clean error instead of emitting silently-wrong code.
    #[test]
    fn unsupported_op_is_rejected() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut b = Builder::new(&mut function);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(7);
            // VarDump needs the full runtime and is not lowered yet.
            let _ = b.emit(
                Op::VarDump,
                vec![v],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        assert!(generate(&module, Emit::Executable).is_err());
    }

    /// Runs the generated `main` command module under `wasmer` (when present) and
    /// asserts a clean exit. Skips with a `SKIPPED` line if `wasmer` is not installed, and fails
    /// when `ELEPHC_TEST_REQUIRE_WASM_HOSTS` is set.
    #[test]
    fn main_module_runs_under_wasmer() {
        use std::process::Command;
        if !wasmer_available() {
            return; // wasmer not available; skipped loudly (or failed under REQUIRE_WASM_HOSTS)
        }
        let wat = generate(&main_condbr_module(), Emit::Executable).expect("main should lower");
        let bytes = assemble_and_validate(&wat);
        let dir = unique_tmp_dir("cmd");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("main.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let status = Command::new("wasmer")
            .arg("run")
            .arg(&path)
            .status()
            .expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(status.success(), "wasmer run failed: {status}");
    }

    /// Generates and validates a command (main-bearing) module, runs it under
    /// `wasmer`, and returns its trimmed stdout. Validation always runs; the run
    /// is skipped (returns `None`) when `wasmer` is absent.
    fn run_main(module: &Module) -> Option<String> {
        let wat = generate(module, Emit::Executable).expect("module should lower");
        let bytes = assemble_and_validate(&wat);
        if !wasmer_available() {
            return None;
        }
        let dir = unique_tmp_dir("run");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("m.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let out = std::process::Command::new("wasmer")
            .arg("run")
            .arg(&path)
            .output()
            .expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            out.status.success(),
            "wasmer run failed: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            wat
        );
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Verifies `echo` of integers writes correct decimal text to stdout, covering
    /// positive, negative, and zero values via the `__rt_echo_i64` runtime helper.
    #[test]
    fn echo_integers_writes_to_stdout() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            for v in [42_i64, -7, 0, 1000000] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "42-701000000");
        }
    }

    /// Verifies `echo` of floats writes correct `%.14G` text to stdout via the
    /// `__rt_echo_f64` runtime helper, covering fractional, integer-valued, zero,
    /// negative, INF, and NAN floats. Each value's text was verified against `php -r`
    /// by the ftoa suite (S4) and the mixed cast_string tests (S6d); this test
    /// exercises the scalar-float `EchoValue` lowering + `__rt_echo_f64` glue
    /// (`f64.reinterpret_i64` -> `__rt_ftoa` -> `fd_write`).
    #[test]
    fn echo_float_writes_to_stdout() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // (value, PHP %.14G text) — all confirmed against `php -r`.
            for v in [1.9_f64, 100.0, 0.0, -1.5, f64::INFINITY, f64::NAN] {
                let c = b.emit_const_f64(v);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "1.91000-1.5INFNAN");
        }
    }

    /// Verifies `echo` of a Mixed cell holding a float routes through the tag-2 arm
    /// of `__rt_mixed_write_stdout` (wired to `__rt_echo_f64`) and writes `%.14G`
    /// text. `MixedBox` of a float operand stamps runtime tag 2, so this exercises
    /// the previously-deferred mixed-float stdout path end to end.
    #[test]
    fn echo_mixed_float_writes_to_stdout() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let flt = b.emit_const_f64(1.9);
            let m = b
                .emit(
                    Op::MixedBox,
                    vec![flt],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![m],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "1.9");
        }
    }

    /// A closure whose only visible parameter is variadic — `function (...$parts) { ... }` —
    /// called with three arguments, echoing `count($parts)`.
    ///
    /// The wrapper is what this exercises: the argument buffer a closure call builds already
    /// holds Mixed cells in call order, and a packed variadic parameter reads exactly that
    /// representation, so the wrapper gathers the tail into a fresh array instead of unboxing a
    /// single slot. Three arguments in, `3` out; a wrapper that forwarded slot 0 as the array
    /// would answer whatever `count` makes of one cell.
    #[test]
    fn closure_variadic_tail_collects_every_argument_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_main_0");
        let packed = PhpType::Array(Box::new(PhpType::Mixed));

        let mut body = Function::new("__eir_closure_main_0".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "parts".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Array),
            php_type: packed.clone(),
            by_ref: false,
            variadic: true,
        });
        let slot = body.add_local(
            Some("parts".to_string()),
            IrType::Heap(IrHeapKind::Array),
            packed.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let parts = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), packed.clone());
            let count = b
                .emit(
                    Op::ArrayLen,
                    vec![parts],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: Some(count) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let mut arguments = vec![callable];
            for value in [7_i64, 8, 9] {
                arguments.push(b.emit_const_i64(value));
            }
            let count = b
                .emit(
                    Op::ClosureCall,
                    arguments,
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![count],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "3");
        }
    }

    /// End-to-end P7a1: builds a real closure body (`__eir_closure_main_0`, one int param,
    /// returns `x * 2`) plus a `main` that emits `ClosureNew` (resolving the body name from
    /// the module string pool), `ClosureCall` (boxes 42 into the uniform Mixed-cell arg
    /// buffer, dispatches through `__rt_closure_call`, unboxes the int result), and
    /// `EchoValue`. Exercises the actual `lower_closure_new`/`lower_closure_call` Rust
    /// paths + the `inst.rs` dispatch arms + symbol naming + the wrapper/if-ladder
    /// emission, which the hand-written-body unit tests in `closures.rs` do not cover.
    #[test]
    fn closure_call_int_doubles_arg_e2e() {
        let mut module = Module::new(Target::wasm());
        // Intern the closure body name into the string pool so ClosureNew's Data immediate
        // resolves to "__eir_closure_main_0" (ClosureNew uses the strings pool, not the
        // function_names pool that Op::Call uses).
        let name_id = module.data.intern_string("__eir_closure_main_0");

        // Closure body: one visible by-value int param, returns x * 2.
        let mut body = Function::new("__eir_closure_main_0".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "p1".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_p1 = body.add_local(Some("p1".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(slot_p1, IrType::I64, PhpType::Int);
            let two = b.emit_const_i64(2);
            let doubled = b
                .emit(Op::IMul, vec![x, two], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(doubled) });
        }
        module.add_closure(body);

        // main: create the closure, call it with 42, echo the int result (84).
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let arg = b.emit_const_i64(42);
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable, arg],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "84");
        }
    }

    /// End-to-end first-class callable of a no-capture user free function (P7d2a),
    /// modeling `function foo(int $x): int { return $x + 1; } $f = foo(...); echo $f(21);`.
    /// `main` lowers `Op::FirstClassCallableNew` (the real `lower_first_class_callable_new`
    /// path: `generate()` registers `foo` in the FCC entry registry, the descriptor is
    /// stamped kind-6/Function with the unified ladder index, and `emit_closure_dispatch`
    /// emits the FCC wrapper + ladder arm), then statically calls `foo(21)` via `Op::Call`
    /// (the call resolves at compile time, as PHP does), echoes the int result, and
    /// releases the descriptor (`Op::Release` -> kind-6 `__rt_callable_descriptor_release`).
    /// Asserts stdout "22": proves the descriptor materializes, the module validates with
    /// the FCC wrapper present, and the program runs + exits cleanly without trapping.
    #[test]
    fn first_class_callable_free_fn_e2e() {
        let mut module = Module::new(Target::wasm());
        // `foo` is interned into BOTH pools: the strings pool (FCC's Data immediate, read
        // by `lower_first_class_callable_new`) and the function_names pool (Op::Call's
        // Data immediate). The two pools carry independent DataIds.
        let fcc_name = module.data.intern_string("foo");
        let call_name = module.data.intern_function_name("foo");

        // foo(int $x): int { return $x + 1; }
        let mut foo = Function::new("foo".to_string(), IrType::I64, PhpType::Int);
        foo.params.push(FunctionParam {
            name: "x".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let foo_x = foo.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut foo);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(foo_x, IrType::I64, PhpType::Int);
            let one = b.emit_const_i64(1);
            let sum = b
                .emit(Op::IAdd, vec![x, one], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_function(foo);

        // main: $f = foo(...); echo $f(21);  (the call resolves statically to Op::Call)
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // $f = foo(...): materialize the first-class callable descriptor.
            let desc = b
                .emit(
                    Op::FirstClassCallableNew,
                    Vec::new(),
                    Some(Immediate::ProfiledData {
                        data: fcc_name,
                        strict_php: true,
                        named_callable: false,
                    }),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            // echo $f(21): the call statically resolves to foo, returning 22.
            let arg = b.emit_const_i64(21);
            let result = b
                .emit(
                    Op::Call,
                    vec![arg],
                    Some(Immediate::Data(call_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            // Release the owning-temporary descriptor (no leak).
            let _ = b.emit(
                Op::Release,
                vec![desc],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "22");
        }
    }

    /// End-to-end P7a1 float arm: closure body `(float) -> float` returns `x * 2.0`; main
    /// calls it with 1.9 and echoes the result. Exercises the F64 unbox (`cast_float` +
    /// `f64.reinterpret_i64`) and box (`f64.reinterpret_i64` + `from_value` tag 2) arms
    /// of `unbox_arg_wat`/`box_result_wat`/`unbox_result_cell` through the real lowering.
    #[test]
    fn closure_call_float_doubles_arg_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_main_1");

        let mut body = Function::new("__eir_closure_main_1".to_string(), IrType::F64, PhpType::Float);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "p1".to_string(),
            ir_type: IrType::F64,
            php_type: PhpType::Float,
            by_ref: false,
            variadic: false,
        });
        let slot_p1 = body.add_local(Some("p1".to_string()), IrType::F64, PhpType::Float, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(slot_p1, IrType::F64, PhpType::Float);
            let two = b.emit_const_f64(2.0);
            let doubled = b
                .emit(Op::FMul, vec![x, two], None, IrType::F64, PhpType::Float, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(doubled) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let arg = b.emit_const_f64(1.9);
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable, arg],
                    None,
                    IrType::F64,
                    PhpType::Float,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "3.8");
        }
    }

    /// End-to-end P7a1 multi-arg arm: closure body `(int, int) -> int` returns `a + b`;
    /// main calls it with 3 and 4 and echoes 7. Exercises the arg-buffer loop with two
    /// 16-byte slots and the wrapper's multi-param unbox (two `cast_int` unboxes).
    #[test]
    fn closure_call_int_two_args_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_main_2");

        let mut body = Function::new("__eir_closure_main_2".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "a".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        body.params.push(FunctionParam {
            name: "b".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_a = body.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let slot_b = body.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b.emit_load_local(slot_a, IrType::I64, PhpType::Int);
            let bb = b.emit_load_local(slot_b, IrType::I64, PhpType::Int);
            let sum = b.emit_iadd(a, bb);
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let arg_a = b.emit_const_i64(3);
            let arg_b = b.emit_const_i64(4);
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable, arg_a, arg_b],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// End-to-end P7a1 void arm: closure body `(int) -> void` echoes its arg and returns
    /// void; main calls it with 7 (discarding the void result). Exercises the wrapper's
    /// `box_result_wat` Void arm (boxes a null cell) and `lower_closure_call`'s void
    /// result branch (releases the returned null cell instead of unboxing).
    #[test]
    fn closure_call_void_body_echoes_arg_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_main_3");

        let mut body = Function::new("__eir_closure_main_3".to_string(), IrType::Void, PhpType::Void);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "p1".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_p1 = body.add_local(Some("p1".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(slot_p1, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![x],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let arg = b.emit_const_i64(7);
            let _ = b.emit(
                Op::ClosureCall,
                vec![callable, arg],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// End-to-end P7a1 string arm: closure body `(string) -> string` returns its arg
    /// unchanged; main calls it with "hi" and echoes the result. Exercises the Str unbox
    /// (`cast_string` + `i64.extend_i32_u` len) and box (`from_value` tag 1 persist +
    /// `decref_any` source) arms through the real lowering, including the owned-copy
    /// transfer across the wrapper/body boundary.
    #[test]
    fn closure_call_string_identity_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_main_4");
        let hi = module.data.intern_string("hi");

        let mut body = Function::new("__eir_closure_main_4".to_string(), IrType::Str, PhpType::Str);
        body.flags.is_closure = true;
        body.params.push(FunctionParam {
            name: "p1".to_string(),
            ir_type: IrType::Str,
            php_type: PhpType::Str,
            by_ref: false,
            variadic: false,
        });
        let slot_p1 = body.add_local(Some("p1".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(slot_p1, IrType::Str, PhpType::Str);
            b.terminate(Terminator::Return { value: Some(x) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let arg = b.emit_const_str(hi);
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable, arg],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    // -------------------------------------------------------------------------
    // P7b: by-value closure captures (end-to-end through real generate()).
    // Each test builds a closure body whose trailing params are captures (with
    // `flags.closure_capture_count` set) and a `main` that `ClosureNew`s with the
    // capture operands, `ClosureCall`s, and echoes. These exercise the actual
    // `lower_closure_new` stamp path + the per-closure tag table + the wrapper's
    // `unbox_capture_wat` descriptor-slot unbox, which the hand-written-body unit
    // tests in `closures.rs` do not cover. AssocArray (tag 5) and Object (tag 6)
    // captures share the `Heap(Array|Hash|Object)` stamp/unbox/release arm with the
    // Array capture test below (the release walk treats 4/5/6 identically); they are
    // covered by parity rather than a dedicated e2e here.
    // -------------------------------------------------------------------------

    /// P7b int capture (tag 0): body `() -> int { return $n + 5 }` capturing `$n = 10`
    /// echoes "15". Exercises the i64 stamp + `unbox_capture_wat` I64 int arm.
    #[test]
    fn closure_capture_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_int_0");

        let mut body = Function::new("__eir_closure_cap_int_0".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_n = body.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_load_local(slot_n, IrType::I64, PhpType::Int);
            let five = b.emit_const_i64(5);
            let sum = b.emit_iadd(n, five);
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let cap_n = b.emit_const_i64(10);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_n],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "15");
        }
    }

    /// P7b string capture (tag 1): body `() -> Str { return $s }` capturing `$s = "hi"`
    /// echoes "hi". The capture operand is a `ConstStr` (Persistent) so the stamp path
    /// takes the `__rt_str_persist` arm (owned copy for the descriptor); the wrapper
    /// `unbox_capture_wat` Str arm increfs the captured string for the body. Exercises
    /// the 2-word slot (ptr at +0, len at +8) and the tag-1 release walk.
    #[test]
    fn closure_capture_str_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_str_0");
        let hi = module.data.intern_string("hi");

        let mut body = Function::new("__eir_closure_cap_str_0".to_string(), IrType::Str, PhpType::Str);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "s".to_string(),
            ir_type: IrType::Str,
            php_type: PhpType::Str,
            by_ref: false,
            variadic: false,
        });
        let slot_s = body.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let s = b.emit_load_local(slot_s, IrType::Str, PhpType::Str);
            b.terminate(Terminator::Return { value: Some(s) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let cap_s = b.emit_const_str(hi);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_s],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    /// P7b float capture (tag 2): body `() -> float { return $f * 2.0 }` capturing
    /// `$f = 1.5` echoes "3". Exercises the `f64.store` stamp + `unbox_capture_wat` F64
    /// arm (no refcount; tag 2 is outside the release set).
    #[test]
    fn closure_capture_float_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_flt_0");

        let mut body = Function::new("__eir_closure_cap_flt_0".to_string(), IrType::F64, PhpType::Float);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "f".to_string(),
            ir_type: IrType::F64,
            php_type: PhpType::Float,
            by_ref: false,
            variadic: false,
        });
        let slot_f = body.add_local(Some("f".to_string()), IrType::F64, PhpType::Float, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let f = b.emit_load_local(slot_f, IrType::F64, PhpType::Float);
            let two = b.emit_const_f64(2.0);
            let doubled = b
                .emit(Op::FMul, vec![f, two], None, IrType::F64, PhpType::Float, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(doubled) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let cap_f = b.emit_const_f64(1.5);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_f],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::F64,
                    PhpType::Float,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "3");
        }
    }

    /// P7b two-int captures (source-order slot mapping): body `() -> int { return $a * $b }`
    /// capturing `$a = 3, $b = 4` echoes "12". Exercises multi-capture stamp ordering
    /// (slot i = `[desc+32+i*16]`) and the wrapper unboxing both captures in param order.
    #[test]
    fn closure_capture_two_values_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_two_0");

        let mut body = Function::new("__eir_closure_cap_two_0".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 2;
        body.params.push(FunctionParam {
            name: "a".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        body.params.push(FunctionParam {
            name: "b".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_a = body.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let slot_b = body.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b.emit_load_local(slot_a, IrType::I64, PhpType::Int);
            let bb = b.emit_load_local(slot_b, IrType::I64, PhpType::Int);
            let prod = b
                .emit(Op::IMul, vec![a, bb], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(prod) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let cap_a = b.emit_const_i64(3);
            let cap_b = b.emit_const_i64(4);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_a, cap_b],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "12");
        }
    }

    /// P7b array capture (tag 4): body `() -> int { return count($arr) }` capturing
    /// `$arr = [10, 20]` echoes "2". The capture operand is a loaded local (MaybeOwned)
    /// so the stamp path takes the `__rt_incref` arm; the wrapper `unbox_capture_wat`
    /// Heap arm increfs the container for the body. Exercises the i64 ptr stamp +
    /// tag-4 release walk. AssocArray (5) / Object (6) shares this arm.
    #[test]
    fn closure_capture_array_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_arr_0");
        let arr_ty = PhpType::Array(Box::new(PhpType::Int));

        let mut body = Function::new("__eir_closure_cap_arr_0".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "arr".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Array),
            php_type: arr_ty.clone(),
            by_ref: false,
            variadic: false,
        });
        let slot_arr = body.add_local(
            Some("arr".to_string()),
            IrType::Heap(IrHeapKind::Array),
            arr_ty.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b.emit_load_local(slot_arr, IrType::Heap(IrHeapKind::Array), arr_ty.clone());
            let len = b
                .emit(Op::ArrayLen, vec![arr], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let slot_main_arr = main.add_local(
            Some("arr".to_string()),
            IrType::Heap(IrHeapKind::Array),
            arr_ty.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    arr_ty.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot_main_arr, arr);
            for v in [10_i64, 20] {
                let h = b.emit_load_local(slot_main_arr, IrType::Heap(IrHeapKind::Array), arr_ty.clone());
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![h, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let cap_arr = b.emit_load_local(slot_main_arr, IrType::Heap(IrHeapKind::Array), arr_ty.clone());
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_arr],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "2");
        }
    }

    /// P7b callable capture (tag 10): an inner no-capture closure `(int) -> int { $x+1 }`
    /// is captured by an outer closure `() -> int { $f(100) }`; main creates both, the
    /// outer body invokes the captured inner callable with 100, echoing "101". Exercises
    /// the I64 Callable stamp (Owned transfer, no incref at stamp) + `unbox_capture_wat`
    /// I64 Callable arm (incref for the body) + the tag-10 release walk recursing through
    /// kind 6.
    #[test]
    fn closure_capture_callable_e2e() {
        let mut module = Module::new(Target::wasm());
        let inner_name_id = module.data.intern_string("__eir_closure_cap_call_inner");
        let outer_name_id = module.data.intern_string("__eir_closure_cap_call_outer");

        // Inner closure: (int $x) -> int { return $x + 1 }.
        let mut inner = Function::new("__eir_closure_cap_call_inner".to_string(), IrType::I64, PhpType::Int);
        inner.flags.is_closure = true;
        inner.params.push(FunctionParam {
            name: "x".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_x = inner.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut inner);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let x = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let one = b.emit_const_i64(1);
            let sum = b.emit_iadd(x, one);
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_closure(inner);

        // Outer closure: () -> int { return $f(100) }, capturing the inner callable.
        let mut outer = Function::new("__eir_closure_cap_call_outer".to_string(), IrType::I64, PhpType::Int);
        outer.flags.is_closure = true;
        outer.flags.closure_capture_count = 1;
        outer.params.push(FunctionParam {
            name: "f".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Callable,
            by_ref: false,
            variadic: false,
        });
        let slot_f = outer.add_local(Some("f".to_string()), IrType::I64, PhpType::Callable, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut outer);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let f = b.emit_load_local(slot_f, IrType::I64, PhpType::Callable);
            let arg = b.emit_const_i64(100);
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![f, arg],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: Some(result) });
        }
        module.add_closure(outer);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let inner_callable = b
                .emit(
                    Op::ClosureNew,
                    Vec::new(),
                    Some(Immediate::Data(inner_name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let outer_callable = b
                .emit(
                    Op::ClosureNew,
                    vec![inner_callable],
                    Some(Immediate::Data(outer_name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![outer_callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(out) = run_main(&module) {
            assert_eq!(out, "101");
        }
    }

    // -------------------------------------------------------------------------
    // P7c0a: by-reference local ref-cell ops (end-to-end through real generate()).
    // Each test hand-builds the EIR that `lower_ref_assign` / `lower_foreach`
    // produce for a PHP `=&` alias or a `foreach &$item`, exercising the actual
    // ref-cell lowering in `refcell.rs` (Promote/Alias/Load/Store/Release +
    // IterCurrentValueRef) and the Return owner-release epilogue.
    // -------------------------------------------------------------------------

    /// `$b = 5; $a =& $b; $b = 10; echo $a;` echoes "10". Promotes `$b` into a
    /// 16-byte heap cell holding 5, aliases `$a` to the same cell pointer, stores
    /// 10 through the owner `$b`, then loads through the alias `$a`. Exercises the
    /// I64 single-word cell store/load, alias pointer copy, and the Int epilogue
    /// (free the cell, no payload release).
    #[test]
    fn ref_cell_alias_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_b = f.add_local(Some("b\x00owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);

            // $b = 5
            let c5 = b.emit_const_i64(5);
            b.emit_store_local(slot_b, c5);

            // $a =& $b  (promote $b into a ref cell, then alias $a onto it)
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_b, second: owner_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_a, second: slot_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );

            // $b = 10  (store through the owner slot's cell pointer)
            let c10 = b.emit_const_i64(10);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![c10],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );

            // echo $a  (load through the alias slot's cell pointer)
            let a = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![a],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "10");
        }
    }

    /// Verifies two mutually exclusive promotions of the same local each emit a
    /// runtime initialization guard. Calling both branch directions must release
    /// both object payloads and run the destructor exactly once per call.
    #[test]
    fn ref_cell_promotion_is_runtime_idempotent_across_branches() {
        let mut module = Module::new(Target::wasm());
        let class = "BranchRefCell";
        let class_data = module.data.intern_class_name(class);
        let branch_name = module.data.intern_function_name("branch_ref_cell");
        register_dtor_class(&mut module, class, 1, "D");

        let mut branch =
            Function::new("branch_ref_cell".to_string(), IrType::Void, PhpType::Void);
        branch.params.push(FunctionParam {
            name: "take_then".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Bool,
            by_ref: false,
            variadic: false,
        });
        let condition_slot = branch.add_local(
            Some("take_then".to_string()),
            IrType::I64,
            PhpType::Bool,
            LocalKind::PhpLocal,
        );
        let object_slot = branch.add_local(
            Some("object".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        let owner_slot = branch.add_local(
            Some("object\0owner".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut branch);
            let entry = builder.create_named_block("entry", Vec::new());
            let then_block = builder.create_named_block("then", Vec::new());
            let else_block = builder.create_named_block("else", Vec::new());
            let done = builder.create_named_block("done", Vec::new());
            builder.set_entry(entry);

            builder.position_at_end(entry);
            let object = emit_object_new(&mut builder, class, class_data);
            builder.emit_store_local(object_slot, object);
            let condition =
                builder.emit_load_local(condition_slot, IrType::I64, PhpType::Bool);
            builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: then_block,
                then_args: Vec::new(),
                else_target: else_block,
                else_args: Vec::new(),
            });

            for block in [then_block, else_block] {
                builder.position_at_end(block);
                let _ = builder.emit(
                    Op::PromoteLocalRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlotPair {
                        first: object_slot,
                        second: owner_slot,
                    }),
                    IrType::Void,
                    PhpType::Object(class.to_string()),
                    Ownership::NonHeap,
                );
                builder.terminate(Terminator::Br {
                    target: done,
                    args: Vec::new(),
                });
            }

            builder.position_at_end(done);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(branch);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            for take_then in [true, false] {
                let condition = builder.emit_const_bool(take_then);
                let _ = builder.emit(
                    Op::Call,
                    vec![condition],
                    Some(Immediate::Data(branch_name)),
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        let wat = generate(&module, Emit::Executable).expect("branch promotions should lower");
        assert_eq!(
            wat.matches("ref cell still uninitialized?").count(),
            2,
            "both branch-local promotions need runtime guards:\n{wat}"
        );
        if let Some(output) = run_main(&module) {
            assert_eq!(output, "DD");
        }
    }

    /// Verifies a by-value return loaded from a local ref-cell owns a retained
    /// payload after the callee releases its cell owner. The destructor must run
    /// only when the caller releases the returned object.
    #[test]
    fn acquired_ref_cell_return_survives_owner_epilogue() {
        let mut module = Module::new(Target::wasm());
        let class = "RefCellReturn";
        let class_data = module.data.intern_class_name(class);
        let make_name = module.data.intern_function_name("make_ref_cell_return");
        let marker = module.data.intern_string("A");
        register_dtor_class(&mut module, class, 1, "D");

        let mut make = Function::new(
            "make_ref_cell_return".to_string(),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
        );
        let object_slot = make.add_local(
            Some("object".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        let owner_slot = make.add_local(
            Some("object\0owner".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::RefCell,
        );
        {
            let mut builder = Builder::new(&mut make);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let object = emit_object_new(&mut builder, class, class_data);
            builder.emit_store_local(object_slot, object);
            let _ = builder.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: object_slot,
                    second: owner_slot,
                }),
                IrType::Void,
                PhpType::Object(class.to_string()),
                Ownership::NonHeap,
            );
            let borrowed = builder
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(object_slot)),
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object(class.to_string()),
                    Ownership::MaybeOwned,
                )
                .expect("ref-cell payload");
            let acquired = builder
                .emit(
                    Op::Acquire,
                    vec![borrowed],
                    None,
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object(class.to_string()),
                    Ownership::Owned,
                )
                .expect("owned return payload");
            builder.terminate(Terminator::Return {
                value: Some(acquired),
            });
        }
        module.add_function(make);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let result = builder
                .emit(
                    Op::Call,
                    Vec::new(),
                    Some(Immediate::Data(make_name)),
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object(class.to_string()),
                    Ownership::Owned,
                )
                .expect("object-returning call");
            echo_str(&mut builder, marker);
            let _ = builder.emit(
                Op::Release,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(output) = run_main(&module) {
            assert_eq!(output, "AD");
        }
    }

    /// `$a = 1; $b =& $a; $b = 2; echo $a;` echoes "2". The store goes through the
    /// alias `$b` and the load through the owner `$a` — the reverse direction of
    /// `ref_cell_alias_int_e2e` — confirming both slots dereference the same cell.
    #[test]
    fn ref_cell_alias_target_store_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_a = f.add_local(Some("a\x00owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);

            // $a = 1
            let c1 = b.emit_const_i64(1);
            b.emit_store_local(slot_a, c1);

            // $b =& $a
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_a, second: owner_a }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_b, second: slot_a }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );

            // $b = 2  (store through the alias)
            let c2 = b.emit_const_i64(2);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![c2],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );

            // echo $a  (load through the owner)
            let a = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![a],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "2");
        }
    }

    /// `$s = "hi"; $t =& $s; echo $t;` echoes "hi". Promotes `$s` (persisting the
    /// literal to an owned heap copy stored in the cell at @0 ptr / @8 len), aliases
    /// `$t`, then loads the two-word Str cell back through `$t` and echoes it.
    /// Exercises the Str cell store (promote) and load, and the Str epilogue
    /// (decref the owned string payload, then free the cell).
    #[test]
    fn ref_cell_alias_string_load_e2e() {
        let mut module = Module::new(Target::wasm());
        let hi = module.data.intern_string("hi");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_s = f.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        let owner_s = f.add_local(Some("s\x00owner".to_string()), IrType::Str, PhpType::Str, LocalKind::RefCell);
        let slot_t = f.add_local(Some("t".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);

            // $s = "hi"
            let s_val = b.emit_const_str(hi);
            b.emit_store_local(slot_s, s_val);

            // $t =& $s
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_s, second: owner_s }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_t, second: slot_s }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );

            // echo $t  (load the two-word Str cell: ptr @0, len @8)
            let t = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_t)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![t],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    /// `$r = &$counter->value; $r = 10; echo $counter->value;` then the same over an array
    /// element — `$s = &$nums[1]; $s = 99;` read back through a second alias — printing `10993`.
    ///
    /// A declared property slot and a ref cell already have the same 16-byte shape, so aliasing
    /// one is taking its address, and the proof that it really IS the object's storage rather
    /// than a copy is that the object shows the write: `Op::LoadPropRefCell` produces the
    /// address, `Op::BindRefCellPtr` binds the local, and the `PropGet` afterwards reads the
    /// object's own slot, where a lowering that aliased a copy would print the `0` default.
    ///
    /// `Op::LoadArrayElemRefCell` is the same over the indexed payload, and its two aliases are
    /// at DIFFERENT indices on purpose: the `99` written at index 1 has to come back at index 1
    /// and leave index 2 holding its own `3`, which is what a wrong stride or a wrong header
    /// offset would break.
    #[test]
    fn property_reference_writes_through_to_the_object() {
        let class = "RefCounter";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("value");
        module.class_infos.insert(
            class.to_string(),
            test_class_info(
                1,
                vec![("value".to_string(), PhpType::Int)],
                vec![Some(Expr {
                    kind: ExprKind::IntLiteral(0),
                    span: Span::dummy(),
                })],
                false,
            ),
        );

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let alias = main.add_local(
            Some("r".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        let second = main.add_local(
            Some("second".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        let third = main.add_local(
            Some("third".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let object = emit_object_new_with_args(&mut b, class, class_data, Vec::new());
            let address = b
                .emit(
                    Op::LoadPropRefCell,
                    vec![object],
                    Some(Immediate::Data(prop_data)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::BindRefCellPtr,
                vec![address],
                Some(Immediate::LocalSlot(alias)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let ten = b.emit_const_i64(10);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![ten],
                Some(Immediate::LocalSlot(alias)),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let read = emit_prop_get(&mut b, object, prop_data, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![read],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            // $nums = [1, 2, 3]
            let numbers = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(3)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for value in [1_i64, 2, 3] {
                let value = b.emit_const_i64(value);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![numbers, value],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let alias_element = |b: &mut Builder, index: i64, slot| {
                let index = b.emit_const_i64(index);
                let address = b
                    .emit(
                        Op::LoadArrayElemRefCell,
                        vec![numbers, index],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::BindRefCellPtr,
                    vec![address],
                    Some(Immediate::LocalSlot(slot)),
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            };
            alias_element(&mut b, 1, second);
            let ninety_nine = b.emit_const_i64(99);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![ninety_nine],
                Some(Immediate::LocalSlot(second)),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            );
            alias_element(&mut b, 2, third);
            for slot in [second, third] {
                let value = b
                    .emit(
                        Op::LoadRefCell,
                        Vec::new(),
                        Some(Immediate::LocalSlot(slot)),
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::EchoValue,
                    vec![value],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "10993");
        }
    }

    /// `$s = "x"; $t =& $s; $s = "y"; echo $t;` echoes "y". Mirrors the real
    /// `store_local` lowering for a ref-bound string: load the old cell payload,
    /// release it, acquire the new literal to an owned copy, then store through the
    /// cell pointer (@0 ptr / @8 len). Exercises Str `StoreRefCell` and the balanced
    /// old-payload release so no string leaks across the reassign.
    #[test]
    fn ref_cell_alias_string_store_e2e() {
        let mut module = Module::new(Target::wasm());
        let x = module.data.intern_string("x");
        let y = module.data.intern_string("y");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_s = f.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        let owner_s = f.add_local(Some("s\x00owner".to_string()), IrType::Str, PhpType::Str, LocalKind::RefCell);
        let slot_t = f.add_local(Some("t".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);

            // $s = "x"
            let s_val = b.emit_const_str(x);
            b.emit_store_local(slot_s, s_val);

            // $t =& $s
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_s, second: owner_s }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_t, second: slot_s }),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );

            // $s = "y": load the old cell payload, release it, acquire the new
            // literal, store through the cell pointer.
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_s)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::Release,
                vec![old],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let new_literal = b.emit_const_str(y);
            let new_owned = b
                .emit(
                    Op::Acquire,
                    vec![new_literal],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![new_owned],
                Some(Immediate::LocalSlot(slot_s)),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );

            // echo $t
            let t = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_t)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![t],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "y");
        }
    }

    /// `foreach ([10,20,30] as &$item) { $item *= 10; } echo $arr[0],$arr[1],$arr[2];`
    /// echoes "100200300". Builds the canonical by-ref foreach CFG: IterStart with
    /// the by-ref flag, a header running IterNext into a CondBr, a body that binds
    /// `$item` to the current element address (`IterCurrentValueRef`), loads it,
    /// multiplies by 10, and stores it back in place (`StoreRefCell`), then an exit
    /// that closes the iterator (`IterEnd`, which no PHP program reaches on WASM because the
    /// by-reference `foreach` is refused by name), reads the mutated elements via ArrayGet and
    /// echoes them. Exercises the indexed-array element-address binding and in-place 8-byte
    /// element mutation.
    #[test]
    fn ref_cell_foreach_ref_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_item = f.add_local(Some("item".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let iter_state = f.add_local(
            Some("iter\x00state".to_string()),
            IrType::Heap(IrHeapKind::Iterable),
            PhpType::Iterable,
            LocalKind::IteratorState,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            let header = b.create_named_block("header", Vec::new());
            let body = b.create_named_block("body", Vec::new());
            let exit = b.create_named_block("exit", Vec::new());
            b.set_entry(entry);

            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(3)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [10_i64, 20, 30] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let iter = b
                .emit(
                    Op::IterStart,
                    vec![arr],
                    Some(Immediate::Bool(true)),
                    IrType::Heap(IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::Borrowed,
                )
                .unwrap();
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(header);
            let has_next = b
                .emit(Op::IterNext, vec![iter], None, IrType::I64, PhpType::Bool, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::CondBr {
                cond: has_next,
                then_target: body,
                then_args: Vec::new(),
                else_target: exit,
                else_args: Vec::new(),
            });

            b.position_at_end(body);
            // Bind $item to the current element's in-place address (borrow).
            let _ = b.emit(
                Op::IterCurrentValueRef,
                vec![iter],
                Some(Immediate::LocalSlot(slot_item)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // $item *= 10: load the element, multiply, store it back in place.
            let item = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_item)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let ten = b.emit_const_i64(10);
            let product = b
                .emit(
                    Op::IMul,
                    vec![item, ten],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![product],
                Some(Immediate::LocalSlot(slot_item)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(exit);
            // The loop's exit closes the iterator state, as `lower_foreach` does for a
            // by-reference loop (`Op::IterEnd` names the state slot and takes no operand).
            let _ = b.emit(
                Op::IterEnd,
                Vec::new(),
                Some(Immediate::LocalSlot(iter_state)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            for i in [0_i64, 1, 2] {
                let idx = b.emit_const_i64(i);
                let g = b
                    .emit(
                        Op::ArrayGet,
                        vec![arr, idx],
                        None,
                        IrType::TaggedScalar,
                        PhpType::TaggedScalar,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::EchoValue,
                    vec![g],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "100200300");
        }
    }

    /// `Op::Move` and `Op::Borrow` forward their operand unchanged: a moved int and a borrowed
    /// string echo exactly what went in. No PHP construct emits `Op::Move` (only EIR transforms
    /// may), so this hand-built form is the evidence; `Op::Borrow` has a PHP producer as well,
    /// pinned by `test_cli_wasm_class_name_constants_and_lent_arguments_match_php`.
    #[test]
    fn move_and_borrow_forward_their_operand() {
        let mut module = Module::new(Target::wasm());
        let text = module.data.intern_string("kept");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let number = b.emit_const_i64(41);
            let moved = b
                .emit(
                    Op::Move,
                    vec![number],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![moved],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let string = b.emit_const_str(text);
            let borrowed = b
                .emit(
                    Op::Borrow,
                    vec![string],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Borrowed,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![borrowed],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "41kept");
        }
    }

    /// `$b = 5; $a =& $b; $b = 7; echo $a;` followed by an explicit `Op::ReleaseLocalRefCell`
    /// on the owner: the cell is read through the alias (7) before it is released, and the
    /// function epilogue's own owner release then finds the cleared owner and does nothing, so
    /// the module neither double-frees nor traps. The simple `$a = &$b` that lowers to this on
    /// the native target is refused on WASM today (`retain_local_ref_cell`), so no PHP program
    /// reaches the opcode here and the hand-built form is the evidence.
    #[test]
    fn release_local_ref_cell_clears_the_owner_before_the_epilogue() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_b = f.add_local(Some("b\x00owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let c5 = b.emit_const_i64(5);
            b.emit_store_local(slot_b, c5);
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_b, second: owner_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_a, second: slot_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let c7 = b.emit_const_i64(7);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![c7],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let a = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![a],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::ReleaseLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlot(owner_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// A retain makes the target a second OWNER of the source's ref cell: the owner
    /// refcount at `ptr-12` is bumped, and a write through the original slot is visible
    /// through the alias. `PromoteLocalRefCell(b)`, `AliasLocalRefCell(a -> b)`,
    /// `RetainLocalRefCell(first: b, second: owner_a)` (note the immediate order: source
    /// first, new owner second), then `StoreRefCell(b, 9)` and `LoadRefCell(a)` echo "9".
    #[test]
    fn retain_local_ref_cell_shares_the_owner_e2e() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_b = f.add_local(Some("b\x00owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_a = f.add_local(Some("a\x00owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let c5 = b.emit_const_i64(5);
            b.emit_store_local(slot_b, c5);
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_b, second: owner_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_a, second: slot_b }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // first = SOURCE, second = new OWNER (the inverse of the alias op's order).
            let _ = b.emit(
                Op::RetainLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair { first: slot_b, second: owner_a }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let c9 = b.emit_const_i64(9);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![c9],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let a = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![a],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::ReleaseLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlot(owner_a)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::ReleaseLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlot(owner_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "9");
        }
    }

    /// `Op::MixedUnbox` on a boxed object cell lowers the object arm through
    /// `__rt_mixed_unbox` and answers an object pointer.
    #[test]
    fn mixed_unbox_lowers_object_arm_e2e() {
        let class = "PUnboxE2E";
        let mut module = Module::new(Target::wasm());
        let (class_data, _get_data) = class_with_method(&mut module, class, 1, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(3)));
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let _unboxed = b
                .emit(
                    Op::MixedUnbox,
                    vec![mixed],
                    None,
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Mixed,
                    Ownership::NonHeap,
                )
                .expect("MixedUnbox of a boxed object is admitted");
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("mixed_unbox lowers");
        assert!(wat.contains("__rt_mixed_unbox"), "{wat}");
    }

    /// `Op::PropertyBoundaryCheckedToInt` over a raw int word lowers the range check and
    /// truncation, answering I64/int.
    #[test]
    fn property_boundary_checked_to_int_lowers_e2e() {
        let mut module = Module::new(Target::wasm());
        let msg = module.data.intern_string("typed property must be of type int");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(5);
            let _r = b
                .emit(
                    Op::PropertyBoundaryCheckedToInt,
                    vec![v],
                    Some(Immediate::Data(msg)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("property_boundary_checked_to_int is admitted");
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        generate(&module, Emit::Executable)
            .expect("property_boundary_checked_to_int lowers");
    }

    /// `Op::TypedLocalCheckedToInt` — the declared-int LOCAL boundary, which native lowers in
    /// the same function as the property boundary — lowers through the same path, over a
    /// boxed Mixed cell this time so the unbox dispatch is exercised.
    #[test]
    fn typed_local_checked_to_int_lowers_e2e() {
        let mut module = Module::new(Target::wasm());
        let msg = module.data.intern_string("Typed local $t expects int");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(5);
            let mixed = box_into_mixed(&mut b, v, PhpType::Mixed);
            let _r = b
                .emit(
                    Op::TypedLocalCheckedToInt,
                    vec![mixed],
                    Some(Immediate::Data(msg)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("typed_local_checked_to_int is admitted");
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable)
            .expect("typed_local_checked_to_int lowers");
        assert!(wat.contains("__rt_mixed_unbox"), "{wat}");
        assert!(wat.contains("__rt_fail_error_value"), "{wat}");
    }

    /// `Op::ScalarParamGuard` in the command runtime over a boxed Mixed cell lowers the
    /// coercive/strict check with its Data mode message.
    #[test]
    fn scalar_param_guard_lowers_e2e() {
        let mut module = Module::new(Target::wasm());
        let msg = module.data.intern_string("s\u{1f}param\u{1f}must be of type string");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(7);
            let mixed = box_into_mixed(&mut b, n, PhpType::Mixed);
            let _ = b.emit(
                Op::ScalarParamGuard,
                vec![mixed],
                Some(Immediate::Data(msg)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("scalar_param_guard lowers");
        assert!(wat.contains("__rt_type_word_for_tag"), "{wat}");
    }

    /// The result-carrying `Op::ScalarParamGuard` (modes `i`/`I`/`f`/`F`) lowers the
    /// conversion through the shared coercion helpers and stores the yielded scalar, while
    /// the refusal path still resolves the value's type word for the message.
    #[test]
    fn numeric_scalar_param_guard_lowers_e2e() {
        let mut module = Module::new(Target::wasm());
        let int_msg = module.data.intern_string("i\u{1f}fi(): Argument #1 ($x) must be of type int, \u{1f} given");
        let float_msg = module.data.intern_string("F\u{1f}ff(): Argument #1 ($x) must be of type float, \u{1f} given");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(7);
            let mixed = box_into_mixed(&mut b, n, PhpType::Mixed);
            // A coercive int guard: yields the converted int through __rt_mixed_to_int_core.
            let _guarded = b
                .emit(
                    Op::ScalarParamGuard,
                    vec![mixed],
                    Some(Immediate::Data(int_msg)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("the int guard emits a result");
            // A strict float guard: yields f64 bits through __rt_mixed_to_typed_float.
            let n2 = b.emit_const_i64(3);
            let mixed2 = box_into_mixed(&mut b, n2, PhpType::Mixed);
            let _guarded_float = b
                .emit(
                    Op::ScalarParamGuard,
                    vec![mixed2],
                    Some(Immediate::Data(float_msg)),
                    IrType::F64,
                    PhpType::Float,
                    Ownership::NonHeap,
                )
                .expect("the float guard emits a result");
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("numeric scalar_param_guard lowers");
        assert!(wat.contains("__rt_mixed_to_int_core"), "{wat}");
        assert!(wat.contains("__rt_mixed_to_typed_float"), "{wat}");
        assert!(wat.contains("__rt_type_word_for_tag"), "{wat}");
        assert!(wat.contains("f64.reinterpret_i64"), "{wat}");
    }

    /// `Op::CoreBuiltin` selectors 20/21 lower to the published `__call_strict_types`
    /// global: publish takes one bool operand and no result, read answers an i64 bool.
    #[test]
    fn core_builtin_strictness_pair_lowers_e2e() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let flag = b.emit_const_bool(true);
            let _ = b.emit(
                Op::CoreBuiltin,
                vec![flag],
                Some(Immediate::I64(20)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _read = b.emit(
                Op::CoreBuiltin,
                Vec::new(),
                Some(Immediate::I64(21)),
                IrType::I64,
                PhpType::Bool,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("core_builtin 20/21 lower");
        assert!(wat.contains("__call_strict_types"), "{wat}");
    }

    /// `foreach (["aa","bb"] as &$w) { $w = "X"; } echo $arr[0], $arr[1];` echoes "XX".
    /// This is the highest-risk @8-gating path: string elements live in 16-byte slots
    /// (ptr @0, len @8), so `IterCurrentValueRef` MUST use `elem_size = 16` for Str, and
    /// `StoreRefCell` MUST write both @0 and @8. If either regressed (elem_size 8, or
    /// Str dropping the @8 write), element 0's @8 len would land in element 1's @0 ptr
    /// slot and the readback would corrupt rather than echo "XX". The body mirrors the
    /// real `store_local` for a ref-bound Str: load the old element, release it, acquire
    /// the new literal to an owned copy, store it back in place.
    #[test]
    fn ref_cell_foreach_ref_string_e2e() {
        let mut module = Module::new(Target::wasm());
        let aa = module.data.intern_string("aa");
        let bb = module.data.intern_string("bb");
        let xx = module.data.intern_string("X");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_w = f.add_local(Some("w".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            let header = b.create_named_block("header", Vec::new());
            let body = b.create_named_block("body", Vec::new());
            let exit = b.create_named_block("exit", Vec::new());
            b.set_entry(entry);

            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Str)),
                    Ownership::Owned,
                )
                .unwrap();
            for lit in [aa, bb] {
                let s = b.emit_const_str(lit);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, s],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let iter = b
                .emit(
                    Op::IterStart,
                    vec![arr],
                    Some(Immediate::Bool(true)),
                    IrType::Heap(IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::Borrowed,
                )
                .unwrap();
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(header);
            let has_next = b
                .emit(Op::IterNext, vec![iter], None, IrType::I64, PhpType::Bool, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::CondBr {
                cond: has_next,
                then_target: body,
                then_args: Vec::new(),
                else_target: exit,
                else_args: Vec::new(),
            });

            b.position_at_end(body);
            // Bind $w to the current 16-byte string element slot (borrow).
            let _ = b.emit(
                Op::IterCurrentValueRef,
                vec![iter],
                Some(Immediate::LocalSlot(slot_w)),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            // $w = "X": load the old element, release it, acquire the new literal,
            // store the owned copy back into the 16-byte slot (ptr @0, len @8).
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_w)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::Release,
                vec![old],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let lit = b.emit_const_str(xx);
            let owned = b
                .emit(
                    Op::Acquire,
                    vec![lit],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![owned],
                Some(Immediate::LocalSlot(slot_w)),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(exit);
            for i in [0_i64, 1] {
                let idx = b.emit_const_i64(i);
                let g = b
                    .emit(
                        Op::ArrayGet,
                        vec![arr, idx],
                        None,
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::EchoValue,
                    vec![g],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let _ = b.emit(
                    Op::Release,
                    vec![g],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "XX");
        }
    }

    // ----- P7c0b: by-ref free-function parameters (caller-side temp cell + writeback) -----

    /// Helper: builds the by-ref callee `inc(&$n) { $n = $n + 1; }` (void return). The
    /// body reads the param's cell, adds one, and stores back — the canonical by-ref
    /// mutation. The param is `by_ref: true`; the WASM backend declares it as a single
    /// i32 cell pointer and registers it in `ref_cell_ptrs`.
    fn build_inc_callee(module: &mut Module) -> DataId {
        let inc_name = module.data.intern_function_name("inc");
        let mut f = Function::new("inc".to_string(), IrType::Void, PhpType::Void);
        f.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let slot_n = f.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_n)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let one = b.emit_const_i64(1);
            let sum = b
                .emit(Op::IAdd, vec![old, one], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![sum],
                Some(Immediate::LocalSlot(slot_n)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        inc_name
    }

    /// `inc(&$n) { $n = $n + 1; }` with `$x = 10` echoes "11". Exercises the fresh-local
    /// path: a temp cell mirrors `$x`, the callee mutates it, and the writeback stores
    /// the cell's final value back into `$x`.
    #[test]
    fn by_ref_param_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let inc_name = build_inc_callee(&mut module);
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot_x = f.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let ten = b.emit_const_i64(10);
            b.emit_store_local(slot_x, ten);
            let x = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::Call,
                vec![x],
                Some(Immediate::Data(inc_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let after = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "11");
        }
    }

    /// `swap(&$a, &$b)` swaps two distinct fresh locals; `echo $x*10 + $y` is "21" after
    /// `$x=1; $y=2`. Exercises two distinct temp cells and the writeback of both.
    #[test]
    fn by_ref_param_int_two_e2e() {
        let mut module = Module::new(Target::wasm());
        let swap_name = module.data.intern_function_name("swap");
        let mut f = Function::new("swap".to_string(), IrType::Void, PhpType::Void);
        f.params.push(FunctionParam {
            name: "a".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        f.params.push(FunctionParam {
            name: "b".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let av = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let bv = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_b)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![bv],
                Some(Immediate::LocalSlot(slot_a)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::StoreRefCell,
                vec![av],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let slot_y = m.add_local(Some("y".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let one = b.emit_const_i64(1);
            b.emit_store_local(slot_x, one);
            let two = b.emit_const_i64(2);
            b.emit_store_local(slot_y, two);
            let x = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let y = b.emit_load_local(slot_y, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::Call,
                vec![x, y],
                Some(Immediate::Data(swap_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let xv = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let yv = b.emit_load_local(slot_y, IrType::I64, PhpType::Int);
            let ten = b.emit_const_i64(10);
            let t = b
                .emit(Op::IMul, vec![xv, ten], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let s = b
                .emit(Op::IAdd, vec![t, yv], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![s],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "21");
        }
    }

    /// `double(&$n) { return $n * 2; }` with `$x = 5` echoes "1005" (`$r*100 + $x` =
    /// 10*100 + 5). The callee only reads, so the read-only writeback must leave `$x`
    /// unchanged at 5; a corrupted writeback (e.g. storing the cell value) would yield
    /// 1010.
    #[test]
    fn by_ref_param_read_only_e2e() {
        let mut module = Module::new(Target::wasm());
        let double_name = module.data.intern_function_name("double");
        let mut f = Function::new("double".to_string(), IrType::I64, PhpType::Int);
        f.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let slot_n = f.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let nv = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_n)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let two = b.emit_const_i64(2);
            let r = b
                .emit(Op::IMul, vec![nv, two], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(r) });
        }
        module.add_function(f);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let five = b.emit_const_i64(5);
            b.emit_store_local(slot_x, five);
            let x = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let r = b
                .emit(
                    Op::Call,
                    vec![x],
                    Some(Immediate::Data(double_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let xv = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let hundred = b.emit_const_i64(100);
            let t = b
                .emit(Op::IMul, vec![r, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let s = b
                .emit(Op::IAdd, vec![t, xv], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![s],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "1005");
        }
    }

    /// `sethi(&$s) { $s = "hi"; }` with `$s = "old"` echoes "hi". Exercises the string
    /// refcount writeback: the callee's `store_local` releases the cell's old payload
    /// and stores a new literal, and the caller's writeback persists the cell's final
    /// string into the slot while releasing the slot's old string (copy-on-acquire).
    #[test]
    fn by_ref_param_string_e2e() {
        let mut module = Module::new(Target::wasm());
        let old_lit = module.data.intern_string("old");
        let hi_lit = module.data.intern_string("hi");
        let sethi_name = module.data.intern_function_name("sethi");
        let mut f = Function::new("sethi".to_string(), IrType::Void, PhpType::Void);
        f.params.push(FunctionParam {
            name: "s".to_string(),
            ir_type: IrType::Str,
            php_type: PhpType::Str,
            by_ref: true,
            variadic: false,
        });
        let slot_s = f.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // $s = "hi": release the cell's old payload, acquire the new literal, store it.
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_s)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::Release,
                vec![old],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let lit = b.emit_const_str(hi_lit);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![owned],
                Some(Immediate::LocalSlot(slot_s)),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_s = m.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // $s = "old" (owned heap copy).
            let lit = b.emit_const_str(old_lit);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot_s, owned);
            let s = b.emit_load_local(slot_s, IrType::Str, PhpType::Str);
            let _ = b.emit(
                Op::Call,
                vec![s],
                Some(Immediate::Data(sethi_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let after = b.emit_load_local(slot_s, IrType::Str, PhpType::Str);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    /// `cross(&$a, &$b) { $b = 5; return $a; }` with `cross($x, $x)` echoes "505"
    /// (`$r*100 + $x` = 5*100 + 5). Both args are the same slot `$x`, so slot grouping
    /// must share ONE temp cell: `$b = 5` writes it and `return $a` reads it → 5. Without
    /// grouping (two cells) it would return 10 and echo "1010" — this test catches that
    /// regression.
    #[test]
    fn by_ref_param_same_slot_e2e() {
        let mut module = Module::new(Target::wasm());
        let cross_name = module.data.intern_function_name("cross");
        let mut f = Function::new("cross".to_string(), IrType::I64, PhpType::Int);
        f.params.push(FunctionParam {
            name: "a".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        f.params.push(FunctionParam {
            name: "b".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let slot_a = f.add_local(Some("a".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let slot_b = f.add_local(Some("b".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let five = b.emit_const_i64(5);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![five],
                Some(Immediate::LocalSlot(slot_b)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let av = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_a)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: Some(av) });
        }
        module.add_function(f);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let ten = b.emit_const_i64(10);
            b.emit_store_local(slot_x, ten);
            let x = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let r = b
                .emit(
                    Op::Call,
                    vec![x, x],
                    Some(Immediate::Data(cross_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let xv = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let hundred = b.emit_const_i64(100);
            let t = b
                .emit(Op::IMul, vec![r, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let s = b
                .emit(Op::IAdd, vec![t, xv], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![s],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "505");
        }
    }

    /// `inc(&$n)` where the caller's `$x` is already ref-bound (promoted via `=&`)
    /// echoes "11". Exercises the already-ref-bound path: the operand is `LoadRefCell`,
    /// so the existing cell pointer is shared with the callee (no temp cell, no
    /// writeback); the callee mutates the shared cell and the caller reads it back.
    #[test]
    fn by_ref_param_already_ref_bound_e2e() {
        let mut module = Module::new(Target::wasm());
        let inc_name = build_inc_callee(&mut module);
        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_x = m.add_local(Some("x\u{0}owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // Promote $x into a ref cell (owner slot recorded for the epilogue).
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot_x,
                    second: owner_x,
                }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // $x = 10 (store through the cell pointer).
            let ten = b.emit_const_i64(10);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![ten],
                Some(Immediate::LocalSlot(slot_x)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // Pass $x by-ref: the operand is LoadRefCell, so the existing cell ptr is shared.
            let x = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_x)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::Call,
                vec![x],
                Some(Immediate::Data(inc_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let after = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_x)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "11");
        }
    }

    /// Verifies Mixed values cannot be silently narrowed into integer hash
    /// storage before exact per-tag PHP conversion diagnostics are implemented.
    #[test]
    fn hash_set_mixed_int_cast_fails_closed() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Int),
        };
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            for (k, v) in [(1_i64, 9.5_f64), (2, 7.7)] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                let fv = b.emit_const_f64(v);
                let m = b
                    .emit(
                        Op::MixedBox,
                        vec![fv],
                        None,
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::HashSet,
                    vec![h, key, m],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k1 = b.emit_const_i64(1);
            let g1 = emit_hash_get_int(&mut b, h1, k1);
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k2 = b.emit_const_i64(2);
            let g2 = emit_hash_get_int(&mut b, h2, k2);
            let sum = b
                .emit(Op::IAdd, vec![g1, g2], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![sum],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let error = generate(&module, Emit::Executable)
            .expect_err("Mixed-to-int hash storage must fail capability");
        assert!(
            error
                .to_string()
                .contains("must exactly match concrete storage Int"),
            "{error}"
        );
    }

    /// Verifies Mixed values cannot be silently narrowed into float hash
    /// storage before exact per-tag PHP conversion diagnostics are implemented.
    #[test]
    fn hash_set_mixed_float_cast_fails_closed() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Float),
        };
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(1)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(1);
            let iv = b.emit_const_i64(7);
            let m = b
                .emit(
                    Op::MixedBox,
                    vec![iv],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, m],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k1 = b.emit_const_i64(1);
            let g = emit_hash_get_float(&mut b, h1, k1);
            let two = b.emit_const_f64(2.0);
            let half = b
                .emit(Op::FDiv, vec![g, two], None, IrType::F64, PhpType::Float, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![half],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let error = generate(&module, Emit::Executable)
            .expect_err("Mixed-to-float hash storage must fail capability");
        assert!(
            error
                .to_string()
                .contains("must exactly match concrete storage Float"),
            "{error}"
        );
    }

    /// Verifies Mixed values cannot be silently narrowed into string hash
    /// storage before exact per-tag PHP conversion diagnostics are implemented.
    #[test]
    fn hash_set_mixed_string_cast_fails_closed() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Str),
        };
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(1)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(1);
            let iv = b.emit_const_i64(42);
            let m = b
                .emit(
                    Op::MixedBox,
                    vec![iv],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, m],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k1 = b.emit_const_i64(1);
            let g = emit_hash_get_string(&mut b, h1, k1);
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let error = generate(&module, Emit::Executable)
            .expect_err("Mixed-to-string hash storage must fail capability");
        assert!(
            error
                .to_string()
                .contains("must exactly match concrete storage Str"),
            "{error}"
        );
    }

    /// Generates and validates a command module, runs it under `wasmer`, and
    /// returns its process exit code (not asserting success). Returns `None` when
    /// `wasmer` is absent.
    fn run_main_exit_code(module: &Module) -> Option<i32> {
        let wat = generate(module, Emit::Executable).expect("module should lower");
        let bytes = assemble_and_validate(&wat);
        if !wasmer_available() {
            return None;
        }
        let dir = unique_tmp_dir("exit");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("m.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let out = std::process::Command::new("wasmer")
            .arg("run")
            .arg(&path)
            .output()
            .expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        out.status.code()
    }

    /// Like `run_main`, but passes `args` to the program. Returns trimmed stdout,
    /// or `None` when `wasmer` is absent.
    fn run_main_with_args(module: &Module, args: &[&str]) -> Option<String> {
        let wat = generate(module, Emit::Executable).expect("module should lower");
        let bytes = assemble_and_validate(&wat);
        if !wasmer_available() {
            return None;
        }
        let dir = unique_tmp_dir("args");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("m.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let mut cmd = std::process::Command::new("wasmer");
        cmd.arg("run").arg(&path).arg("--");
        for a in args {
            cmd.arg(a);
        }
        let out = cmd.output().expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            out.status.success(),
            "wasmer run failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Verifies `echo $argc` reports the process argument count (script + args),
    /// via the `__rt_argc` runtime over WASI `args_sizes_get`.
    #[test]
    fn argc_reports_argument_count() {
        let mut module = Module::new(Target::wasm());
        let argc_name = module.data.intern_global_name("argc");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let argc = b
                .emit(
                    Op::LoadGlobal,
                    Vec::new(),
                    Some(Immediate::GlobalName(argc_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![argc],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        // script + two args = 3.
        if let Some(out) = run_main_with_args(&module, &["foo", "bar"]) {
            assert_eq!(out, "3");
        }
    }

    /// Verifies `exit($code)` lowers to WASI `proc_exit` with the integer status.
    #[test]
    fn exit_with_code_sets_process_status() {
        let mut module = Module::new(Target::wasm());
        let exit_name = module.data.intern_function_name("exit");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let code = b.emit_const_i64(3);
            let _ = b.emit(
                Op::LanguageConstructCall,
                vec![code],
                Some(Immediate::Data(exit_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(code) = run_main_exit_code(&module) {
            assert_eq!(code, 3);
        }
    }

    /// Verifies `exit("message")` writes the complete message and exits cleanly.
    #[test]
    fn exit_with_string_prints_before_terminating() {
        let mut module = Module::new(Target::wasm());
        let exit_name = module.data.intern_function_name("exit");
        let message = module.data.intern_string("goodbye");
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_str(message);
            let _ = builder.emit(
                Op::LanguageConstructCall,
                vec![value],
                Some(Immediate::Data(exit_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        if let Some(output) = run_main(&module) {
            assert_eq!(output, "goodbye");
        }
    }

    /// Verifies `exit("message")` performs the same owned-local epilogue as an
    /// ordinary return, so PHP destructors run after the message and before the
    /// WASI process terminates.
    #[test]
    fn exit_runs_owned_local_destructors_before_terminating() {
        let mut module = Module::new(Target::wasm());
        let class = "ExitDtor";
        let class_data = module.data.intern_class_name(class);
        let exit_name = module.data.intern_function_name("exit");
        let message = module.data.intern_string("X");
        register_dtor_class(&mut module, class, 1, "D");

        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        let object_slot = function.add_local(
            Some("object".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let object = emit_object_new(&mut builder, class, class_data);
            builder.emit_store_local(object_slot, object);
            let value = builder.emit_const_str(message);
            let _ = builder.emit(
                Op::LanguageConstructCall,
                vec![value],
                Some(Immediate::Data(exit_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);

        if let Some(output) = run_main(&module) {
            assert_eq!(output, "XD");
        }
    }

    /// Verifies boolean exit arguments use integer status semantics.
    #[test]
    fn exit_with_true_sets_status_one() {
        let mut module = Module::new(Target::wasm());
        let exit_name = module.data.intern_function_name("exit");
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_bool(true);
            let _ = builder.emit(
                Op::LanguageConstructCall,
                vec![value],
                Some(Immediate::Data(exit_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        if let Some(code) = run_main_exit_code(&module) {
            assert_eq!(code, 1);
        }
    }

    /// Verifies `echo` of booleans: true writes "1", false writes nothing.
    #[test]
    fn echo_booleans_writes_to_stdout() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            for v in [true, false, true] {
                let c = b.emit_const_bool(v);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "11");
        }
    }

    /// Verifies `IToStr` renders integers, `true`, and `false` with PHP string
    /// semantics while producing a WAT-valid `(i32 pointer, i64 length)` result.
    #[test]
    fn integer_and_boolean_to_string_lowering_matches_php() {
        let mut module = Module::new(Target::wasm());
        let colon = module.data.intern_string(":");
        let pipe = module.data.intern_string("|");
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);

            let integer = builder.emit_const_i64(-42);
            let integer_string = builder
                .emit(
                    Op::IToStr,
                    vec![integer],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("IToStr should produce a string");
            let _ = builder.emit(
                Op::EchoValue,
                vec![integer_string],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let colon = builder.emit_const_str(colon);
            let _ = builder.emit(
                Op::EchoValue,
                vec![colon],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let false_value = builder.emit_const_bool(false);
            let false_string = builder
                .emit(
                    Op::IToStr,
                    vec![false_value],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("false IToStr should produce a string");
            let _ = builder.emit(
                Op::EchoValue,
                vec![false_string],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let pipe = builder.emit_const_str(pipe);
            let _ = builder.emit(
                Op::EchoValue,
                vec![pipe],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let true_value = builder.emit_const_bool(true);
            let true_string = builder
                .emit(
                    Op::IToStr,
                    vec![true_value],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("true IToStr should produce a string");
            let _ = builder.emit(
                Op::EchoValue,
                vec![true_string],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);

        let wat = generate(&module, Emit::Executable).expect("IToStr should lower");
        assert!(
            wat.contains("format PHP integer as decimal string"),
            "{wat}"
        );
        assert!(wat.contains("format normalized PHP boolean"), "{wat}");
        assemble_and_validate(&wat);
        if let Some(output) = run_main(&module) {
            assert_eq!(output, "-42:|1");
        }
    }

    /// Verifies consecutive dynamic `IToStr` values remain stable when both are
    /// live across concatenation instead of aliasing the formatter scratch.
    #[test]
    fn integer_and_boolean_string_results_are_stable_across_concat() {
        let mut module = Module::new(Target::wasm());
        let separator = module.data.intern_string("|");
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);

            let left = builder.emit_const_i64(-42);
            let left = builder
                .emit(
                    Op::IToStr,
                    vec![left],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("left integer conversion");
            let right = builder.emit_const_i64(123);
            let right = builder
                .emit(
                    Op::IToStr,
                    vec![right],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("right integer conversion");
            let integers = builder
                .emit(
                    Op::StrConcat,
                    vec![left, right],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("integer concatenation");
            let _ = builder.emit(
                Op::EchoValue,
                vec![integers],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let separator = builder.emit_const_str(separator);
            let _ = builder.emit(
                Op::EchoValue,
                vec![separator],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );

            let true_value = builder.emit_const_bool(true);
            let true_value = builder
                .emit(
                    Op::IToStr,
                    vec![true_value],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("true conversion");
            let false_value = builder.emit_const_bool(false);
            let false_value = builder
                .emit(
                    Op::IToStr,
                    vec![false_value],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("false conversion");
            let booleans = builder
                .emit(
                    Op::StrConcat,
                    vec![true_value, false_value],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .expect("boolean concatenation");
            let _ = builder.emit(
                Op::EchoValue,
                vec![booleans],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);

        if let Some(output) = run_main(&module) {
            assert_eq!(output, "-42123|1");
        }
    }

    /// Verifies `echo "Hello, WASM!"` of a string literal writes the exact bytes to
    /// stdout via a data segment + `__rt_echo_str`.
    #[test]
    fn echo_string_literal_writes_to_stdout() {
        let mut module = Module::new(Target::wasm());
        let hello = module.data.intern_string("Hello, WASM!");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let s = b.emit_const_str(hello);
            let _ = b.emit(
                Op::EchoValue,
                vec![s],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "Hello, WASM!");
        }
    }

    /// Verifies chained string concatenation `"Hello, " . "WASM" . "!"` produces the
    /// correct bytes — exercising the concat buffer + `__rt_concat` and proving the
    /// result pointer addresses the freshly-assembled region after two appends.
    #[test]
    fn chained_concat_echoes_correctly() {
        let mut module = Module::new(Target::wasm());
        let s1 = module.data.intern_string("Hello, ");
        let s2 = module.data.intern_string("WASM");
        let s3 = module.data.intern_string("!");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v1 = b.emit_const_str(s1);
            let v2 = b.emit_const_str(s2);
            let c12 = b
                .emit(Op::StrConcat, vec![v1, v2], None, IrType::Str, PhpType::Str, Ownership::Borrowed)
                .unwrap();
            let v3 = b.emit_const_str(s3);
            let c123 = b
                .emit(Op::StrConcat, vec![c12, v3], None, IrType::Str, PhpType::Str, Ownership::Borrowed)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![c123],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "Hello, WASM!");
        }
    }

    /// Verifies a boxed key routes through php's key coercion helper and, for an
    /// `array<int>` read, unwraps the helper's cell into the int|null TAGGED pair.
    ///
    /// Execution truth is held by the countdown/mkey probes (byte-identical to
    /// `php -n` under node AND wasmer); this pins the emitted lowering so a
    /// regression is visible without a runtime.
    #[test]
    fn mixed_key_reads_apply_php_key_coercion() {
        let mut module = Module::new(Target::wasm());
        let key = module.data.intern_string("01");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(Op::ArrayNew, vec![], Some(Immediate::Capacity(1)),
                      IrType::Heap(IrHeapKind::Array),
                      PhpType::Array(Box::new(PhpType::Int)), Ownership::Owned)
                .unwrap();
            let ten = b.emit_const_i64(10);
            let arr = b
                .emit(Op::ArrayPush, vec![arr, ten], None, IrType::Heap(IrHeapKind::Array),
                      PhpType::Array(Box::new(PhpType::Int)), Ownership::Owned)
                .unwrap();
            let ks = b.emit_const_str(key);
            let hit = b
                .emit(Op::ArrayGetMixedKeySilent, vec![arr, ks], None,
                      IrType::TaggedScalar, PhpType::TaggedScalar, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(Op::IsNull, vec![hit], None, IrType::I64, PhpType::Bool,
                           Ownership::NonHeap);
            let _ = b.emit(Op::Release, vec![arr], None, IrType::Void, PhpType::Void,
                           Ownership::NonHeap);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("boxed-key read should lower");
        assert!(wat.contains("call $__rt_array_get_mixed_index"), "{wat}");
        assert!(wat.contains("boxed string key"), "{wat}");
        assert!(
            wat.contains("tagged tag (0 int, 8 null)"),
            "the array<int> result must unwrap to the tagged pair: {wat}"
        );
        assert!(wat.contains("$__rt_str_canonical_int"), "{wat}");
    }

    /// Verifies `settype($float, "integer")` lowers to the `(int)` cast's own conversion
    /// plus a slot write-back, on the shape the real EIR produces: the checker retypes
    /// post-settype loads to int, so the local merges to a BOXED Mixed slot while the
    /// pre-call load is flow-typed float.
    ///
    /// Execution truth is held by `codegen::cli::test_cli_wasm_settype_float_to_integer_matches_php`
    /// (byte-identical to `php -n`); this pins the emitted lowering — including the
    /// float unbox's `f64.reinterpret_i64`, which `__rt_mixed_cast_float`'s raw-bits
    /// return made mandatory and the transfer layer used to drop.
    #[test]
    fn settype_float_to_integer_narrows_the_slot_in_place() {
        let mut module = Module::new(Target::wasm());
        let type_name = module.data.intern_string("integer");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("y".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let init = b.emit_const_f64(3.14);
            b.emit_store_local(slot, init);
            let var = b.emit_load_local(slot, IrType::F64, PhpType::Float);
            let name = b.emit_const_str(type_name);
            let _ok = b
                .emit(
                    Op::RuntimeCall,
                    vec![var, name],
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                        RuntimeFnId::Settype,
                    ))),
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("settype should lower");
        assert!(
            wat.contains("unbox f64 payload from mixed cell"),
            "the flow-typed float load must unbox the Mixed slot: {wat}"
        );
        assert!(
            wat.contains("reinterpret cast bits as f64"),
            "`__rt_mixed_cast_float` answers RAW BITS; dropping the reinterpret fails validation: {wat}"
        );
        assert!(
            wat.contains("release the slot's previous cell (null-safe)"),
            "a boxed slot's previous cell must be released before the write-back: {wat}"
        );
        assert!(wat.contains("settype answers true"), "{wat}");
    }

    /// Builds `f()` that concatenates two literals, feeds the result to `inet_ntop`, and
    /// returns either that concatenation (`terminator_reads_it`) or an unrelated literal.
    ///
    /// The concatenation has exactly ONE instruction user (the call), so only a terminator
    /// operand can make it shared.
    fn ntop_of_a_concat_module(terminator_reads_it: bool) -> Module {
        let mut module = Module::new(Target::wasm());
        let left = module.data.intern_string("ab");
        let right = module.data.intern_string("cd");
        let other = module.data.intern_string("ef");
        let mut f = Function::new("f".to_string(), IrType::Str, PhpType::Str);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let left = b.emit_const_str(left);
            let right = b.emit_const_str(right);
            let other = b.emit_const_str(other);
            let joined = b
                .emit(
                    Op::StrConcat,
                    vec![left, right],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::MaybeOwned,
                )
                .unwrap();
            let packed = b
                .emit(
                    Op::RuntimeCall,
                    vec![joined],
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                        RuntimeFnId::InetNtop,
                    ))),
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = packed;
            let returned = if terminator_reads_it { joined } else { other };
            b.terminate(Terminator::Return { value: Some(returned) });
        }
        module.add_function(f);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        module
    }

    /// Verifies a value a TERMINATOR still reads is not an "unshared temporary".
    ///
    /// The predicate counted instruction operands only, so a concatenation whose single
    /// instruction use was `inet_ntop` and whose other use was `return` was freed by the call
    /// lowering while the return still read it. The control (nothing else reads it) must keep
    /// the free, or the guard would be a blanket refusal.
    #[test]
    fn a_value_a_terminator_reads_is_not_an_unshared_temporary() {
        let freed = "the cast's private copy of the argument";
        let shared = generate(&ntop_of_a_concat_module(true), Emit::Executable)
            .expect("shared shape should lower");
        assert!(!shared.contains(freed), "freed a value `return` still reads: {shared}");
        let sole = generate(&ntop_of_a_concat_module(false), Emit::Executable)
            .expect("sole-use shape should lower");
        assert!(sole.contains(freed), "the sole-use control lost its free: {sole}");
    }

    /// Builds `f()` that concatenates two literals, persists the result and returns either the
    /// persisted copy plus the original (`terminator_reads_it`) or only the copy.
    fn persisted_concat_module(terminator_reads_it: bool) -> Module {
        let mut module = Module::new(Target::wasm());
        let left = module.data.intern_string("ab");
        let right = module.data.intern_string("cd");
        let mut f = Function::new("f".to_string(), IrType::Str, PhpType::Str);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let left = b.emit_const_str(left);
            let right = b.emit_const_str(right);
            let joined = b
                .emit(Op::StrConcat, vec![left, right], None, IrType::Str, PhpType::Str, Ownership::MaybeOwned)
                .unwrap();
            let copy = b
                .emit(Op::StrPersist, vec![joined], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            let returned = if terminator_reads_it { joined } else { copy };
            b.terminate(Terminator::Return { value: Some(returned) });
        }
        module.add_function(f);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        module
    }

    /// Verifies a string a TERMINATOR still reads is not freed by the persist that copies it.
    ///
    /// The concatenation has one instruction user (the persist); only the `return` operand can
    /// make it shared. The control, where nothing else reads it, must keep the free.
    #[test]
    fn a_persisted_string_a_terminator_reads_is_not_freed() {
        let freed = "free the original block: the copy replaced it";
        let shared = generate(&persisted_concat_module(true), Emit::Executable)
            .expect("shared shape should lower");
        assert!(!shared.contains(freed), "freed a string `return` still reads: {shared}");
        let sole = generate(&persisted_concat_module(false), Emit::Executable)
            .expect("sole-use shape should lower");
        assert!(sole.contains(freed), "the sole-use control lost its free: {sole}");
    }

    /// Verifies `print_r` lowers through the runtime renderer.
    ///
    /// A WAT pin only: hand-built EIR skips pipeline invariants the real front end
    /// establishes (the same reason the boxed-key test above pins text instead of
    /// executing), so byte-level truth is held by
    /// `codegen::cli::test_cli_wasm_print_r_matches_php`, which compiles real PHP and
    /// runs it — capture mode, echo mode, nested containers, php's own 151 bytes.
    #[test]
    fn print_r_renders_php_bytes_for_nested_containers() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(Op::ArrayNew, vec![], Some(Immediate::Capacity(2)),
                      IrType::Heap(IrHeapKind::Array),
                      PhpType::Array(Box::new(PhpType::Int)), Ownership::Owned)
                .unwrap();
            let seven = b.emit_const_i64(7);
            let arr = b
                .emit(Op::ArrayPush, vec![arr, seven], None, IrType::Heap(IrHeapKind::Array),
                      PhpType::Array(Box::new(PhpType::Int)), Ownership::Owned)
                .unwrap();
            let nine = b.emit_const_i64(9);
            let arr = b
                .emit(Op::ArrayPush, vec![arr, nine], None, IrType::Heap(IrHeapKind::Array),
                      PhpType::Array(Box::new(PhpType::Int)), Ownership::Owned)
                .unwrap();
            let flag = b.emit_const_i64(0);
            let _true_result = b
                .emit(
                    Op::RuntimeCall,
                    vec![arr, flag],
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                        RuntimeFnId::PrintR,
                    ))),
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(Op::Release, vec![arr], None, IrType::Void, PhpType::Void,
                           Ownership::NonHeap);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        let wat = generate(&module, Emit::Executable).expect("print_r should lower");
        assert!(wat.contains("call $__rt_print_r"), "{wat}");
        assert!(wat.contains("render php's print_r form"), "{wat}");
    }

    /// Verifies `++` on strings carries and wraps the way php does: `"z"` wraps to a
    /// prepended `"aa"`, `"9"` converts numerically to int 10, and `"Zz9"` carries
    /// through all three character classes to `"AAa0"`.
    #[test]
    fn str_inc_dec_carries_and_wraps_like_php() {
        let mut module = Module::new(Target::wasm());
        let cases = [("z", "aa"), ("9", "10"), ("Zz9", "AAa0")];
        let ids: Vec<_> = cases
            .iter()
            .map(|(seed, _)| module.data.intern_string(seed))
            .collect();
        let sep = module.data.intern_string("|");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            for id in ids {
                let seed = b.emit_const_str(id);
                let bumped = b
                    .emit(
                        Op::StrIncDec,
                        vec![seed],
                        Some(Immediate::I64(1)),
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::EchoValue,
                    vec![bumped],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let _ = b.emit(
                    Op::Release,
                    vec![bumped],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let s = b.emit_const_str(sep);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![s],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "aa|10|AAa0|");
        }
    }

    /// Verifies `strlen` of a string literal returns the byte length (the literal's
    /// data-segment length), checked via `wasmer --invoke`.
    #[test]
    fn strlen_of_literal_invokes_correctly() {
        let mut module = Module::new(Target::wasm());
        let s_id = module.data.intern_string("héllo"); // 6 bytes (é is 2 bytes UTF-8)
        let mut f = Function::new("slen".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let s = b.emit_const_str(s_id);
            let len = b
                .emit(Op::StrLen, vec![s], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_slen", &[]) {
            assert_eq!(o, "6");
        }
    }

    /// Verifies `Op::StrPersist` yields an independently owned copy of the same bytes.
    ///
    /// EIR inserts this wherever a string has to outlive whatever produced it — most visibly when
    /// a function RETURNS one. The copy has to compare equal in LENGTH and content to the source,
    /// and live at a different address, which is what "independently owned" means here: the
    /// literal it came from sits in a data segment the release path must never free.
    #[test]
    fn str_persist_copies_a_literal_into_owned_heap_bytes() {
        let mut module = Module::new(Target::wasm());
        let s_id = module.data.intern_string("héllo");
        let mut f = Function::new("plen".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let s = b.emit_const_str(s_id);
            let owned = b
                .emit(
                    Op::StrPersist,
                    vec![s],
                    None,
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let len = b
                .emit(
                    Op::StrLen,
                    vec![owned],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_function(f);

        let wat = generate(&module, Emit::Executable).expect("StrPersist lowers");
        assert!(
            wat.contains("call $__rt_str_persist"),
            "StrPersist must reach the runtime helper that owns the copy"
        );
        // The persisted length is the source length, so the byte count survives the copy.
        if let Some(o) = invoke(&module, "fn_plen", &[]) {
            assert_eq!(o, "6");
        }
    }

    // ----- P7c: by-ref closure captures (caller-side promote + retroactive routing) -----

    /// Helper: builds a by-ref int capture closure body `() { $n = $n + by }` (void).
    /// The body reads the cell's value via `LoadRefCell`, adds `by`, and stores back via
    /// `StoreRefCell` — the canonical by-ref mutation through the shared cell. The capture
    /// param is `by_ref: true`; the WASM backend declares it as a single i32 cell pointer
    /// and registers it in `ref_cell_ptrs` (P7c0b body side).
    fn build_by_ref_int_capture_body(module: &mut Module, name: &str, by: i64) -> DataId {
        let name_id = module.data.intern_string(name);
        let mut body = Function::new(name.to_string(), IrType::Void, PhpType::Void);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let slot_n = body.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_n)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let add = b.emit_const_i64(by);
            let sum = b
                .emit(Op::IAdd, vec![old, add], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![sum],
                Some(Immediate::LocalSlot(slot_n)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_closure(body);
        name_id
    }

    /// `$x = 10; fn() use(&$x) { $x = $x + 1; }(); echo $x;` echoes "11". Exercises the core
    /// P7c path: `lower_closure_new` promotes `$x` into a ref-cell (retain-store + register
    /// ref_cell_ptrs + owner + release-old), the body mutates the cell, and the caller's
    /// post-call `LoadLocal($x)` retroactively routes through the cell (Edit B) to read 11.
    #[test]
    fn by_ref_capture_int_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = build_by_ref_int_capture_body(&mut module, "__eir_closure_byref_int_0", 1);
        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let ten = b.emit_const_i64(10);
            b.emit_store_local(slot_x, ten);
            let cap = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            let after = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "11");
        }
    }

    /// `$x = 0; $f = fn() use(&$x) { $x = $x + 1; }; $f(); $f(); echo $x;` echoes "2".
    /// Exercises repeated mutation through the persistent cell: each call mutates the
    /// same cell, and the retroactive `LoadLocal`/`StoreLocal` routing stays consistent
    /// across calls (no re-promote, no stale slot read).
    #[test]
    fn by_ref_capture_int_twice_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = build_by_ref_int_capture_body(&mut module, "__eir_closure_byref_int_tw", 1);
        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let zero = b.emit_const_i64(0);
            b.emit_store_local(slot_x, zero);
            let cap = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            for _ in 0..2 {
                let _ = b
                    .emit(
                        Op::ClosureCall,
                        vec![callable],
                        None,
                        IrType::Void,
                        PhpType::Void,
                        Ownership::NonHeap,
                    );
            }
            let after = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "2");
        }
    }

    /// `$s = "old"; fn() use(&$s) { $s = "hi"; }(); echo $s;` echoes "hi". Exercises the
    /// string by-ref capture refcount balance: promote persists an owned copy into the
    /// cell and `release_old_slot_value` frees the slot's old ptr; the body releases the
    /// cell's old string and stores the new owned copy; the owner epilogue frees the cell
    /// payload + block. Copy-on-acquire means the slot and cell hold distinct pointers.
    #[test]
    fn by_ref_capture_string_e2e() {
        let mut module = Module::new(Target::wasm());
        let old_lit = module.data.intern_string("old");
        let hi_lit = module.data.intern_string("hi");
        let name_id = module.data.intern_string("__eir_closure_byref_str_0");

        let mut body = Function::new("__eir_closure_byref_str_0".to_string(), IrType::Void, PhpType::Void);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "s".to_string(),
            ir_type: IrType::Str,
            php_type: PhpType::Str,
            by_ref: true,
            variadic: false,
        });
        let slot_s = body.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // $s = "hi": release the cell's old payload, acquire the new literal, store it.
            let old = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_s)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::Release,
                vec![old],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let lit = b.emit_const_str(hi_lit);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            let _ = b.emit(
                Op::StoreRefCell,
                vec![owned],
                Some(Immediate::LocalSlot(slot_s)),
                IrType::Void,
                PhpType::Str,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_closure(body);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_s = m.add_local(Some("s".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let lit = b.emit_const_str(old_lit);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot_s, owned);
            let cap = b.emit_load_local(slot_s, IrType::Str, PhpType::Str);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            let after = b.emit_load_local(slot_s, IrType::Str, PhpType::Str);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    /// `echo $x; fn() use(&$x) { $x = $x * 2; }(); echo $x;` with `$x = 5` echoes "510".
    /// The first echo reads the slot directly (not yet promoted); `ClosureNew` then
    /// promotes `$x`, seeding the cell from the slot's current value (5); the second
    /// echo routes through the cell (retroactive LoadLocal) and reads the mutated 10.
    /// Guards that the promote initializes the cell from the slot's live value and that
    /// pre-promote vs post-promote reads agree.
    #[test]
    fn by_ref_capture_read_after_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = build_by_ref_int_capture_body(&mut module, "__eir_closure_byref_read", 5);
        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let five = b.emit_const_i64(5);
            b.emit_store_local(slot_x, five);
            let before = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![before],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let cap = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            let after = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "510");
        }
    }

    /// `$x = 1; $f = fn() use(&$x) { $x += 10; }; $g = fn() use(&$x) { $x += 100; }; $f(); $g();
    /// echo $x;` echoes "111". Both closures capture `&$x`; the second `ClosureNew` finds
    /// `ref_cell_ptrs[$x]` already set and reuses the existing cell (the promote guard in
    /// `promote_local_for_by_ref_capture`), so both descriptors share one cell. Guards
    /// against a re-alloc that would split the two closures' view of `$x`.
    #[test]
    fn by_ref_capture_double_e2e() {
        let mut module = Module::new(Target::wasm());
        let f_id = build_by_ref_int_capture_body(&mut module, "__eir_closure_byref_dbl_f", 10);
        let g_id = build_by_ref_int_capture_body(&mut module, "__eir_closure_byref_dbl_g", 100);
        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let one = b.emit_const_i64(1);
            b.emit_store_local(slot_x, one);
            let cap_f = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let f = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_f],
                    Some(Immediate::Data(f_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let cap_g = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let g = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_g],
                    Some(Immediate::Data(g_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b
                .emit(Op::ClosureCall, vec![f], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let _ = b
                .emit(Op::ClosureCall, vec![g], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let after = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "111");
        }
    }

    /// `$x = 10; fn() use(&$x) {}(); $y =& $x; $y = 20; echo $x;` echoes "20". Exercises
    /// the Edit F idempotency guard: after the by-ref capture promotes `$x`
    /// (`ref_cell_ptrs[$x]` set), the `=&` alias emits `Op::PromoteLocalRefCell($x)`,
    /// which must be a no-op (not re-alloc + read stale dangling slot locals → UAF, nor
    /// register a second owner → double-free). `Op::AliasLocalRefCell($y, $x)` then binds
    /// `$y` to the existing cell; mutating through `$y` is visible through `$x`. Without
    /// the guard this traps (UAF) or double-frees at exit.
    #[test]
    fn by_ref_capture_then_alias_e2e() {
        let mut module = Module::new(Target::wasm());
        // No-op closure body: captures &$x and does nothing.
        let name_id = module.data.intern_string("__eir_closure_byref_alias_0");
        let mut body = Function::new("__eir_closure_byref_alias_0".to_string(), IrType::Void, PhpType::Void);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: true,
            variadic: false,
        });
        let _slot_n = body.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_closure(body);

        let mut m = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        m.flags.is_main = true;
        let slot_x = m.add_local(Some("x".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        let owner_x = m.add_local(Some("x\u{0}owner".to_string()), IrType::I64, PhpType::Int, LocalKind::RefCell);
        let slot_y = m.add_local(Some("y".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut m);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let ten = b.emit_const_i64(10);
            b.emit_store_local(slot_x, ten);
            // Capture &$x: promotes $x into a ref-cell (ref_cell_ptrs[$x] set).
            let cap = b.emit_load_local(slot_x, IrType::I64, PhpType::Int);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            // $y =& $x: the EIR emits PromoteLocalRefCell($x) (must no-op, already promoted)
            // then AliasLocalRefCell($y, $x) to bind $y to $x's cell.
            let _ = b.emit(
                Op::PromoteLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot_x,
                    second: owner_x,
                }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::AliasLocalRefCell,
                Vec::new(),
                Some(Immediate::LocalSlotPair {
                    first: slot_y,
                    second: slot_x,
                }),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // $y = 20 (store through $y's cell, which is $x's cell).
            let twenty = b.emit_const_i64(20);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![twenty],
                Some(Immediate::LocalSlot(slot_y)),
                IrType::Void,
                PhpType::Int,
                Ownership::NonHeap,
            );
            // echo $x reads through $x's cell (aliased to $y) → 20.
            let after = b
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot_x)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(m);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "20");
        }
    }

    // ----- P7d1: Mixed/Union closure captures (by-value + by-ref) -----

    /// P7d1 Mixed by-value capture (tag 7): main boxes an int (7) into a kind-5 Mixed
    /// cell, captures it by value (`ClosureNew` stamps one i32 ptr + incref for the
    /// borrowed operand, tag 7), the body loads the capture and returns the cell
    /// unchanged (`box_result_wat` Heap(Mixed) arm forwards it), and the caller
    /// `EchoValue`s the `ClosureCall` result via `__rt_mixed_write_stdout` -> "7".
    /// Exercises the Mixed accept in `reject_unsupported_capture`, the `Heap|Mixed`
    /// arms in `stamp_capture_slot` + `unbox_capture_wat`, and the tag-7 descriptor
    /// release walk at main exit. Asserts stdout only (the by-value incref leak is
    /// pre-existing and tracked as P7d0).
    #[test]
    fn closure_capture_mixed_by_value_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_mixed_bv");

        let mut body = Function::new(
            "__eir_closure_cap_mixed_bv".to_string(),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "m".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: false,
            variadic: false,
        });
        let slot_m = body.add_local(
            Some("m".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let mv = b.emit_load_local(slot_m, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            b.terminate(Terminator::Return { value: Some(mv) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let slot_m_main = main.add_local(
            Some("m".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(7);
            let cell = box_into_mixed(&mut b, v, PhpType::Mixed);
            b.emit_store_local(slot_m_main, cell);
            let cap = b.emit_load_local(slot_m_main, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// P7d1 ordinary-union by-value capture: main boxes an int into the canonical
    /// Mixed storage for `int|string`, captures it by value, and returns its runtime
    /// value tag. This proves union metadata is normalized consistently at the EIR
    /// transfer boundary and the captured Mixed cell survives the descriptor round trip.
    #[test]
    fn closure_capture_union_by_value_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_union_bv");
        let union_ty = PhpType::Union(vec![PhpType::Int, PhpType::Str]);

        let mut body = Function::new("__eir_closure_cap_union_bv".to_string(), IrType::I64, PhpType::Int);
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "u".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Mixed),
            php_type: union_ty.clone(),
            by_ref: false,
            variadic: false,
        });
        let slot_u = body.add_local(
            Some("u".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            union_ty.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let uv = b.emit_load_local(slot_u, IrType::Heap(IrHeapKind::Mixed), union_ty.clone());
            let tag = b
                .emit(
                    Op::MixedTagOf,
                    vec![uv],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return { value: Some(tag) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let slot_u_main = main.add_local(
            Some("u".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            union_ty.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(7);
            let cell = box_into_mixed(&mut b, v, union_ty.clone());
            b.emit_store_local(slot_u_main, cell);
            let cap = b.emit_load_local(slot_u_main, IrType::Heap(IrHeapKind::Mixed), union_ty.clone());
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "0");
        }
    }

    /// P7d1 Mixed by-ref capture (0xFF tag): main boxes an int (1) into a Mixed cell,
    /// `ClosureNew` promotes the caller local into a persistent ref-cell (P7c
    /// machinery; the Ptr-repr retain-store handles a Mixed cell), the body builds a
    /// fresh Mixed cell (int 9) and `StoreRefCell`s it through the cell, and the
    /// caller's post-call `LoadLocal` retroactively routes through the cell to read
    /// the new cell, echoing "9". Exercises the by-ref Mixed accept (the only by-ref
    /// change is the `reject_unsupported_capture` lift; promote + `unbox_by_ref` +
    /// `StoreRefCell` are Ptr-agnostic) and confirms a Mixed cell flows through the
    /// by-ref capture machinery. The body does not release the cell's prior payload
    /// (consistent with the single-call, stdout-only P7b/P7c test style).
    #[test]
    fn closure_capture_mixed_by_ref_e2e() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_mixed_br");

        let mut body = Function::new(
            "__eir_closure_cap_mixed_br".to_string(),
            IrType::Void,
            PhpType::Void,
        );
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "m".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: true,
            variadic: false,
        });
        let slot_m = body.add_local(
            Some("m".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(9);
            let new_cell = box_into_mixed(&mut b, v, PhpType::Mixed);
            let _ = b.emit(
                Op::StoreRefCell,
                vec![new_cell],
                Some(Immediate::LocalSlot(slot_m)),
                IrType::Void,
                PhpType::Mixed,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let slot_x = main.add_local(
            Some("x".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_i64(1);
            let cell = box_into_mixed(&mut b, v, PhpType::Mixed);
            b.emit_store_local(slot_x, cell);
            let cap = b.emit_load_local(slot_x, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::ClosureCall,
                vec![callable],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let after = b.emit_load_local(slot_x, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![after],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "9");
        }
    }

    // ----- P7d1b: Iterable closure captures (by-value) -----

    /// Rejects mutation through abstract `Iterable` storage before WAT emission.
    ///
    /// The runtime pointer has no statically proven indexed-array layout or
    /// element representation at that type boundary, so `ArrayPush` cannot
    /// safely choose a helper or preserve a PHP runtime tag.
    #[test]
    fn iterable_mutation_without_concrete_storage_fails_closed() {
        let mut module = Module::new(Target::wasm());
        let name_id = module.data.intern_string("__eir_closure_cap_iter_bv");

        let mut body = Function::new(
            "__eir_closure_cap_iter_bv".to_string(),
            IrType::I64,
            PhpType::Int,
        );
        body.flags.is_closure = true;
        body.flags.closure_capture_count = 1;
        body.params.push(FunctionParam {
            name: "arr".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Iterable),
            php_type: PhpType::Iterable,
            by_ref: false,
            variadic: false,
        });
        let slot_arr = body.add_local(
            Some("arr".to_string()),
            IrType::Heap(IrHeapKind::Iterable),
            PhpType::Iterable,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut body);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b.emit_load_local(slot_arr, IrType::Heap(IrHeapKind::Iterable), PhpType::Iterable);
            let len = b
                .emit(Op::ArrayLen, vec![arr], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_closure(body);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let slot_main_arr = main.add_local(
            Some("arr".to_string()),
            IrType::Heap(IrHeapKind::Iterable),
            PhpType::Iterable,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot_main_arr, arr);
            for v in [10_i64, 20] {
                let h = b.emit_load_local(slot_main_arr, IrType::Heap(IrHeapKind::Iterable), PhpType::Iterable);
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![h, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let cap_arr = b.emit_load_local(slot_main_arr, IrType::Heap(IrHeapKind::Iterable), PhpType::Iterable);
            let callable = b
                .emit(
                    Op::ClosureNew,
                    vec![cap_arr],
                    Some(Immediate::Data(name_id)),
                    IrType::I64,
                    PhpType::Callable,
                    Ownership::Owned,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::ClosureCall,
                    vec![callable],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![result],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        let error = generate(&module, Emit::Executable)
            .expect_err("abstract Iterable mutation must fail capability");
        assert!(
            error.to_string().contains(
                "array write requires Array<T>/Heap(Array), got Heap(Iterable)/Iterable"
            ),
            "unexpected error: {error}"
        );
    }

    // ----- P2: scalar instruction lowering, observed via wasmer --invoke -----

    /// Returns whether the `wasmer` CLI is available; a missing host skips loudly or, under
/// `ELEPHC_TEST_REQUIRE_WASM_HOSTS`, fails (see `test_support`).
    fn wasmer_available() -> bool {
        crate::codegen_wasm::test_support::wasmer_available()
    }

    /// Builds a single non-main function taking `nparams` i64 parameters. The
    /// `body` closure receives the loaded parameter values and returns the value
    /// the function returns. This mirrors real EIR: parameters are local slots
    /// accessed via `LoadLocal`.
    fn make_fn(
        name: &str,
        nparams: usize,
        ret_ir: IrType,
        ret_php: PhpType,
        body: impl FnOnce(&mut Builder, &[ValueId]) -> ValueId,
    ) -> Module {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new(name.to_string(), ret_ir, ret_php);
        let mut slots = Vec::new();
        for i in 0..nparams {
            f.params.push(FunctionParam {
                name: format!("p{i}"),
                ir_type: IrType::I64,
                php_type: PhpType::Int,
                by_ref: false,
                variadic: false,
            });
            slots.push(f.add_local(
                Some(format!("p{i}")),
                IrType::I64,
                PhpType::Int,
                LocalKind::PhpLocal,
            ));
        }
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let loaded: Vec<ValueId> = slots
                .iter()
                .map(|s| b.emit_load_local(*s, IrType::I64, PhpType::Int))
                .collect();
            let result = body(&mut b, &loaded);
            b.terminate(Terminator::Return { value: Some(result) });
        }
        module.add_function(f);
        module
    }

    /// Generates and validates the module's wasm, then invokes `export` under
    /// `wasmer` with `args`, returning the trimmed stdout. Validation always runs;
    /// the run is skipped (returns `None`) when `wasmer` is absent.
    fn invoke(module: &Module, export: &str, args: &[&str]) -> Option<String> {
        let wat = generate(module, Emit::Executable).expect("module should lower");
        let bytes = assemble_and_validate(&wat);
        if !wasmer_available() {
            return None;
        }
        let dir = unique_tmp_dir("inv");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("m.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let resolved_export = export
            .strip_prefix("fn_")
            .map(user_function_symbol)
            .unwrap_or_else(|| export.to_string());
        let mut cmd = std::process::Command::new("wasmer");
        cmd.arg("run")
            .arg("--invoke")
            .arg(&resolved_export)
            .arg(&path)
            .arg("--");
        for a in args {
            cmd.arg(a);
        }
        let out = cmd.output().expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            out.status.success(),
            "wasmer --invoke {resolved_export} failed: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            wat
        );
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Runs a command module expected to fail and returns its status code and stderr.
    ///
    /// The module is always assembled and validated. Execution is skipped when
    /// Wasmer is unavailable, matching the other host-dependent WASM tests.
    fn run_main_failure(module: &Module) -> Option<(Option<i32>, String)> {
        let wat = generate(module, Emit::Executable).expect("failing module should lower");
        let bytes = assemble_and_validate(&wat);
        if !wasmer_available() {
            return None;
        }
        let dir = unique_tmp_dir("failure");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("m.wasm");
        std::fs::write(&path, &bytes).expect("write wasm");
        let out = std::process::Command::new("wasmer")
            .arg("run")
            .arg(&path)
            .output()
            .expect("run wasmer");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!out.status.success(), "failure path unexpectedly succeeded\n{wat}");
        Some((
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        ))
    }

    /// Builds a `main` command containing one integer binary operation.
    fn int_binop_main(op: Op, lhs: i64, rhs: i64, result_type: IrType, php_type: PhpType) -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let lhs = builder.emit_const_i64(lhs);
            let rhs = builder.emit_const_i64(rhs);
            let _ = builder.emit(
                op,
                vec![lhs, rhs],
                None,
                result_type,
                php_type,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        module
    }

    /// Builds a `main` command containing one floating-point division.
    fn float_div_main(lhs: f64, rhs: f64) -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let lhs = builder.emit_const_f64(lhs);
            let rhs = builder.emit_const_f64(rhs);
            let _ = builder.emit(
                Op::FDiv,
                vec![lhs, rhs],
                None,
                IrType::F64,
                PhpType::Float,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        module
    }

    /// Builds a two-i64-parameter function applying one EIR binary op to the args.
    fn int_binop_fn(name: &str, op: Op) -> Module {
        make_fn(name, 2, IrType::I64, PhpType::Int, |b, p| {
            b.emit(op, vec![p[0], p[1]], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .expect("binop produces a value")
        })
    }

    /// Builds a function returning PHP truthiness for one string literal.
    fn string_truthiness_fn(value: &str) -> Module {
        let mut module = Module::new(Target::wasm());
        let literal = module.data.intern_string(value);
        let mut function =
            Function::new("string_truthiness".to_string(), IrType::I64, PhpType::Bool);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let string = builder.emit_const_str(literal);
            let truthy = builder
                .emit(
                    Op::IsTruthy,
                    vec![string],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .expect("truthiness produces a value");
            builder.terminate(Terminator::Return {
                value: Some(truthy),
            });
        }
        module.add_function(function);
        module
    }

    /// Builds a function returning truthiness for one `(payload, tag)` scalar.
    fn tagged_truthiness_fn() -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function =
            Function::new("tagged_truthiness".to_string(), IrType::I64, PhpType::Bool);
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::TaggedScalar,
            php_type: PhpType::TaggedScalar,
            by_ref: false,
            variadic: false,
        });
        let slot = function.add_local(
            Some("value".to_string()),
            IrType::TaggedScalar,
            PhpType::TaggedScalar,
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value =
                builder.emit_load_local(slot, IrType::TaggedScalar, PhpType::TaggedScalar);
            let truthy = builder
                .emit(
                    Op::IsTruthy,
                    vec![value],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .expect("truthiness produces a value");
            builder.terminate(Terminator::Return {
                value: Some(truthy),
            });
        }
        module.add_function(function);
        module
    }

    /// Builds a function checking whether an integer payload is PHP null.
    fn integer_is_null_fn(value: i64) -> Module {
        let mut module = Module::new(Target::wasm());
        let mut function =
            Function::new("integer_is_null".to_string(), IrType::I64, PhpType::Bool);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_i64(value);
            let is_null = builder
                .emit(
                    Op::IsNull,
                    vec![value],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .expect("is_null produces a value");
            builder.terminate(Terminator::Return {
                value: Some(is_null),
            });
        }
        module.add_function(function);
        module
    }

    /// Verifies PHP string and tagged-scalar truthiness, including `"0"` and null.
    #[test]
    fn truthiness_matches_php_for_strings_and_tagged_scalars() {
        for (value, expected) in [("", "0"), ("0", "0"), ("00", "1"), ("x", "1")] {
            if let Some(output) = invoke(
                &string_truthiness_fn(value),
                "fn_string_truthiness",
                &[],
            ) {
                assert_eq!(output, expected, "truthiness mismatch for {value:?}");
            }
        }
        if let Some(output) = invoke(
            &tagged_truthiness_fn(),
            "fn_tagged_truthiness",
            &["9223372036854775806", "8"],
        ) {
            assert_eq!(output, "0");
        }
        if let Some(output) = invoke(
            &tagged_truthiness_fn(),
            "fn_tagged_truthiness",
            &["7", "0"],
        ) {
            assert_eq!(output, "1");
        }
    }

    /// Verifies a tagged scalar holding a float (tag 2) is judged by float truthiness, like
    /// `empty()`: the `-0.0` bit pattern is nonzero but false, and a NaN warns.
    ///
    /// No PHP shape was found that stores a float into a tagged slot (the slots are `int|null`
    /// and int-array reads), so this pins the lowering directly.
    #[test]
    fn tagged_float_truthiness_uses_the_float_helper() {
        let mut with_main = tagged_truthiness_fn();
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            b.terminate(Terminator::Return { value: None });
        }
        with_main.add_function(main);
        let wat = generate(&with_main, Emit::Executable).expect("lowers");
        assert!(
            wat.contains("PHP float truthiness of a tagged float, warning on a NaN"),
            "a tag-2 payload is tested as raw bits: {wat}"
        );
        for (bits, tag, expected) in [
            ("-9223372036854775808", "2", "0"),
            ("0", "2", "0"),
            ("4609434218613702656", "2", "1"),
            ("7", "0", "1"),
        ] {
            if let Some(output) = invoke(&tagged_truthiness_fn(), "fn_tagged_truthiness", &[bits, tag]) {
                assert_eq!(output, expected, "bits {bits} tag {tag}");
            }
        }
    }

    /// Verifies an integer equal to the internal null sentinel remains a PHP integer.
    #[test]
    fn integer_null_sentinel_value_is_not_misclassified() {
        if let Some(output) = invoke(
            &integer_is_null_fn(9_223_372_036_854_775_806),
            "fn_integer_is_null",
            &[],
        ) {
            assert_eq!(output, "0");
        }
    }

    /// Verifies integer add/sub/mul/and/intdiv/mod compute correct values.
    #[test]
    fn int_arithmetic_invokes_correctly() {
        // Validation always runs inside invoke(); value checks run under wasmer.
        if let Some(o) = invoke(&int_binop_fn("add", Op::IAdd), "fn_add", &["10", "7"]) {
            assert_eq!(o, "17");
        }
        if let Some(o) = invoke(&int_binop_fn("sub", Op::ISub), "fn_sub", &["10", "7"]) {
            assert_eq!(o, "3");
        }
        if let Some(o) = invoke(&int_binop_fn("mul", Op::IMul), "fn_mul", &["6", "7"]) {
            assert_eq!(o, "42");
        }
        if let Some(o) = invoke(&int_binop_fn("band", Op::IBitAnd), "fn_band", &["6", "3"]) {
            assert_eq!(o, "2");
        }
        if let Some(o) = invoke(&int_binop_fn("idiv", Op::ISDiv), "fn_idiv", &["17", "5"]) {
            assert_eq!(o, "3");
        }
        if let Some(o) = invoke(&int_binop_fn("imod", Op::ISMod), "fn_imod", &["17", "5"]) {
            assert_eq!(o, "2");
        }
    }

    /// Verifies PHP shift counts are not masked modulo 64 like raw WebAssembly shifts.
    #[test]
    fn integer_shifts_match_php_at_word_boundaries() {
        if let Some(output) = invoke(&int_binop_fn("shl", Op::IShl), "fn_shl", &["1", "64"]) {
            assert_eq!(output, "0");
        }
        if let Some(output) = invoke(&int_binop_fn("shr", Op::IShrA), "fn_shr", &["-1", "64"]) {
            assert_eq!(output, "-1");
        }
        if let Some(output) = invoke(&int_binop_fn("shr", Op::IShrA), "fn_shr", &["1", "100"]) {
            assert_eq!(output, "0");
        }
    }

    /// Verifies signed modulo follows the dividend sign and handles MIN modulo -1.
    #[test]
    fn integer_modulo_matches_php_signed_edges() {
        let modulo = || int_binop_fn("mod", Op::ISMod);
        if let Some(output) = invoke(&modulo(), "fn_mod", &["5", "-2"]) {
            assert_eq!(output, "1");
        }
        if let Some(output) = invoke(&modulo(), "fn_mod", &["-5", "2"]) {
            assert_eq!(output, "-1");
        }
        if let Some(output) = invoke(
            &modulo(),
            "fn_mod",
            &["-9223372036854775808", "-1"],
        ) {
            assert_eq!(output, "0");
        }
    }

    /// Verifies arithmetic traps become deterministic PHP-classified failures.
    #[test]
    fn arithmetic_error_paths_report_php_failures() {
        let cases = [
            (
                int_binop_main(Op::ISDiv, 1, 0, IrType::I64, PhpType::Int),
                "DivisionByZeroError: Division by zero",
            ),
            (
                int_binop_main(Op::ISMod, 1, 0, IrType::I64, PhpType::Int),
                "DivisionByZeroError: Modulo by zero",
            ),
            (
                int_binop_main(Op::IShl, 1, -1, IrType::I64, PhpType::Int),
                "ArithmeticError: Bit shift by negative number",
            ),
            (
                int_binop_main(
                    Op::ISDiv,
                    i64::MIN,
                    -1,
                    IrType::I64,
                    PhpType::Int,
                ),
                "ArithmeticError: Division of PHP_INT_MIN by -1 is not an integer",
            ),
            (
                int_binop_main(Op::IDiv, 1, 0, IrType::F64, PhpType::Float),
                "DivisionByZeroError: Division by zero",
            ),
        ];
        for (module, expected) in cases {
            if let Some((status, stderr)) = run_main_failure(&module) {
                assert_eq!(status, Some(255), "{stderr}");
                assert!(stderr.contains(expected), "{stderr}");
            }
        }
        if let Some((status, stderr)) = run_main_failure(&float_div_main(1.0, -0.0)) {
            assert_eq!(status, Some(255), "{stderr}");
            assert!(
                stderr.contains("DivisionByZeroError: Division by zero"),
                "{stderr}"
            );
        }
    }

    /// Verifies checked integer arithmetic boxes exact results as ints and
    /// promotes add/sub/multiply overflow results to floats like PHP.
    #[test]
    fn checked_integer_arithmetic_promotes_overflow_to_float() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let cases = [
                (Op::ICheckedAdd, 10, 7),
                (Op::ICheckedSub, 10, 7),
                (Op::ICheckedMul, 6, 7),
                (Op::ICheckedAdd, i64::MAX, 1),
                (Op::ICheckedSub, i64::MIN, 1),
                (Op::ICheckedMul, i64::MIN, -1),
            ];
            for (op, lhs, rhs) in cases {
                let lhs = builder.emit_const_i64(lhs);
                let rhs = builder.emit_const_i64(rhs);
                let mixed = builder
                    .emit(
                        op,
                        vec![lhs, rhs],
                        None,
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .expect("checked arithmetic produces a mixed value");
                let tag = builder
                    .emit(
                        Op::MixedTagOf,
                        vec![mixed],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .expect("mixed tag produces an integer");
                let _ = builder.emit(
                    Op::EchoValue,
                    vec![tag],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let _ = builder.emit(
                    Op::Release,
                    vec![mixed],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        if let Some(output) = run_main(&module) {
            assert_eq!(output, "000222");
        }
    }

    /// Verifies `Op::MixedNumericBinop` lowers and follows PHP's result typing.
    ///
    /// Both operands are boxed, so the result tag is decided at runtime: two integers
    /// stay an integer (tag 0) unless the operation overflows, and any float operand
    /// makes the result a double (tag 2). Echoing the tag proves the runtime helper
    /// chose the same representation php-src does.
    #[test]
    fn mixed_numeric_binop_matches_php_result_typing() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            // (op, lhs, rhs as float?) -> expected tag: 0 = int, 2 = double.
            let cases = [
                (MixedNumericOp::Add, 10i64, false),
                (MixedNumericOp::Sub, 10, false),
                (MixedNumericOp::Mul, 6, false),
                (MixedNumericOp::Add, i64::MAX, false),
                (MixedNumericOp::Add, 10, true),
            ];
            for (op, lhs, rhs_is_float) in cases {
                let lhs = builder.emit_const_i64(lhs);
                let lhs = builder
                    .emit(
                        Op::MixedBox,
                        vec![lhs],
                        None,
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .expect("boxed left operand");
                let rhs = if rhs_is_float {
                    builder.emit_const_f64(0.5)
                } else {
                    builder.emit_const_i64(7)
                };
                let result = builder
                    .emit(
                        Op::MixedNumericBinop,
                        vec![lhs, rhs],
                        Some(Immediate::MixedNumericOp(op)),
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .expect("mixed numeric binop produces a mixed value");
                let tag = builder
                    .emit(
                        Op::MixedTagOf,
                        vec![result],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .expect("mixed tag produces an integer");
                let _ = builder.emit(
                    Op::EchoValue,
                    vec![tag],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let _ = builder.emit(
                    Op::Release,
                    vec![result],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                let _ = builder.emit(
                    Op::Release,
                    vec![lhs],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        if let Some(output) = run_main(&module) {
            // int, int, int, overflow -> double, float operand -> double
            assert_eq!(output, "00022");
        }
    }

    /// Verifies a checked arithmetic Mixed result NARROWS back to int.
    ///
    /// The Mixed is a widening artefact, not a value PHP ever coerces: `6 * 7` multiplies two
    /// ints and is typed Mixed only because an overflow would promote it to a float. PHP performs
    /// no conversion — the answer is just 42 — so narrowing is exact for everything that did not
    /// overflow, and refusing it turned away arithmetic inside any typed function.
    ///
    /// This is deliberately narrower than "implicit": a genuinely Mixed value reaching a typed
    /// parameter or return IS coerced by PHP, with a `TypeError` or a `Deprecated` this target
    /// cannot raise yet, and `mixed_to_scalar_cast_without_checked_source_fails_closed` pins that
    /// it stays refused.
    #[test]
    fn checked_integer_result_cast_to_int_lowers() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let lhs = builder.emit_const_i64(6);
            let rhs = builder.emit_const_i64(7);
            let mixed = builder
                .emit(
                    Op::ICheckedMul,
                    vec![lhs, rhs],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .expect("checked multiplication produces a mixed value");
            let integer = builder
                .emit(
                    Op::Cast,
                    vec![mixed],
                    Some(Immediate::CastTarget(IrType::I64)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("cast produces an integer");
            let _ = builder.emit(
                Op::EchoValue,
                vec![integer],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = builder.emit(
                Op::Release,
                vec![mixed],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        generate(&module, Emit::Executable)
            .expect("a checked-arithmetic result narrows back to int");
    }

    /// Verifies a Mixed that did NOT come from integer arithmetic still refuses to narrow.
    ///
    /// That is the case PHP really does coerce — a `mixed` reaching a typed parameter or return —
    /// and it carries a `TypeError` or a `Deprecated` this target cannot raise yet. A `mixed`
    /// PARAMETER is the exact shape: its slot has no store to trace back to, so the walk finds no
    /// integer origin. (Boxing a constant would NOT do: an int that has merely been boxed is
    /// integer-derived, which is how a loop-carried counter reaches its Mixed slot.)
    #[test]
    fn mixed_to_scalar_cast_without_checked_source_fails_closed() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let slot = builder.add_local(
                Some("m".to_string()),
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                LocalKind::PhpLocal,
            );
            let mixed = builder.emit_load_local(
                slot,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
            );
            let integer = builder
                .emit(
                    Op::Cast,
                    vec![mixed],
                    Some(Immediate::CastTarget(IrType::I64)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("cast produces an integer");
            let _ = builder.emit(
                Op::EchoValue,
                vec![integer],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        let error = generate(&module, Emit::Executable)
            .expect_err("an implicit Mixed-to-int coercion must fail capability");
        assert!(
            error
                .to_string()
                .contains("Mixed-to-scalar casts require exact per-tag PHP values and diagnostics"),
            "{error}"
        );
    }

    /// Verifies unary integer negation.
    #[test]
    fn int_neg_invokes_correctly() {
        let m = make_fn("neg", 1, IrType::I64, PhpType::Int, |b, p| {
            b.emit(Op::INeg, vec![p[0]], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap()
        });
        if let Some(o) = invoke(&m, "fn_neg", &["5"]) {
            assert_eq!(o, "-5");
        }
    }

    /// Verifies a signed less-than comparison yields an i64 boolean (0/1).
    #[test]
    fn int_compare_invokes_correctly() {
        let lt = || {
            make_fn("lt", 2, IrType::I64, PhpType::Bool, |b, p| {
                b.emit(
                    Op::ICmp,
                    vec![p[0], p[1]],
                    Some(Immediate::CmpPredicate(CmpPredicate::Slt)),
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap()
            })
        };
        if let Some(o) = invoke(&lt(), "fn_lt", &["3", "5"]) {
            assert_eq!(o, "1");
        }
        if let Some(o) = invoke(&lt(), "fn_lt", &["5", "3"]) {
            assert_eq!(o, "0");
        }
    }

    /// Verifies PHP `/` lowers to floating-point division (returns a float).
    #[test]
    fn php_division_returns_float() {
        let m = make_fn("div", 2, IrType::F64, PhpType::Float, |b, p| {
            b.emit(Op::IDiv, vec![p[0], p[1]], None, IrType::F64, PhpType::Float, Ownership::NonHeap)
                .unwrap()
        });
        if let Some(o) = invoke(&m, "fn_div", &["7", "2"]) {
            assert_eq!(o, "3.5");
        }
    }

    /// Verifies recursion: `fib(n) = n<2 ? n : fib(n-1)+fib(n-2)` lowers across
    /// multiple blocks with self-calls and computes fib(10) = 55 under wasmer.
    #[test]
    fn recursive_fib_invokes_correctly() {
        let mut module = Module::new(Target::wasm());
        // Intern the callee name into the module data pool so Op::Call can reference it.
        let fib_name = module.data.intern_function_name("fib");
        let mut f = Function::new("fib".to_string(), IrType::I64, PhpType::Int);
        f.params.push(FunctionParam {
            name: "n".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let slot_n = f.add_local(Some("n".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            let base = b.create_named_block("base", Vec::new());
            let recurse = b.create_named_block("recurse", Vec::new());
            b.set_entry(entry);

            b.position_at_end(entry);
            let n = b.emit_load_local(slot_n, IrType::I64, PhpType::Int);
            let two = b.emit_const_i64(2);
            let cond = b
                .emit(
                    Op::ICmp,
                    vec![n, two],
                    Some(Immediate::CmpPredicate(CmpPredicate::Slt)),
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::CondBr {
                cond,
                then_target: base,
                then_args: Vec::new(),
                else_target: recurse,
                else_args: Vec::new(),
            });

            b.position_at_end(base);
            b.terminate(Terminator::Return { value: Some(n) });

            b.position_at_end(recurse);
            let one = b.emit_const_i64(1);
            let nm1 = b
                .emit(Op::ISub, vec![n, one], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let r1 = b
                .emit(
                    Op::Call,
                    vec![nm1],
                    Some(Immediate::Data(fib_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let two2 = b.emit_const_i64(2);
            let nm2 = b
                .emit(Op::ISub, vec![n, two2], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let r2 = b
                .emit(
                    Op::Call,
                    vec![nm2],
                    Some(Immediate::Data(fib_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let sum = b
                .emit(Op::IAdd, vec![r1, r2], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_function(f);

        if let Some(o) = invoke(&module, "fn_fib", &["10"]) {
            assert_eq!(o, "55");
        }
    }

    /// Verifies an instruction-bearing block now lowers (it previously errored as a
    /// stub): `IAdd` of two constants validates as real wasm.
    #[test]
    fn const_add_lowers_and_validates() {
        let m = make_fn("c", 0, IrType::I64, PhpType::Int, |b, _| {
            let a = b.emit_const_i64(40);
            let c = b.emit_const_i64(2);
            b.emit(Op::IAdd, vec![a, c], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap()
        });
        if let Some(o) = invoke(&m, "fn_c", &[]) {
            assert_eq!(o, "42");
        }
    }

    // ----- P5b: ownership lowering (Acquire / Release / Move) -----

    /// Verifies `Op::Acquire` of a string literal persists it into an owned heap
    /// copy (`__rt_str_persist`) whose bytes echo back correctly.
    #[test]
    fn acquire_string_persists_and_echoes() {
        let mut module = Module::new(Target::wasm());
        let hello = module.data.intern_string("hi there");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let lit = b.emit_const_str(hello);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![owned],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi there");
        }
    }

    /// Verifies the full owned-string lifecycle — `Acquire` (persist to heap),
    /// `EchoValue`, then `Release` (free via `__rt_heap_free_safe`) — echoes the
    /// content and exits cleanly (a corrupt/double free would trap under wasmer).
    #[test]
    fn acquire_echo_release_string_roundtrip() {
        let mut module = Module::new(Target::wasm());
        let s = module.data.intern_string("bye");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let lit = b.emit_const_str(s);
            let owned = b
                .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![owned],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::Release,
                vec![owned],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "bye");
        }
    }

    /// Verifies `Op::Move` forwards a scalar value unchanged (no refcount work).
    #[test]
    fn move_forwards_int_value() {
        let m = make_fn("mv", 1, IrType::I64, PhpType::Int, |b, p| {
            b.emit(Op::Move, vec![p[0]], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap()
        });
        if let Some(o) = invoke(&m, "fn_mv", &["42"]) {
            assert_eq!(o, "42");
        }
    }

    // ----- P5c: indexed-array lowering (ArrayNew / ArrayPush / ArrayLen / ArrayGet) -----

    /// Emits an import-free nullable integer read followed by PHP's integer cast.
    ///
    /// Reactor fixtures use `ArrayGetSilent` because warning-producing `ArrayGet`
    /// intentionally requires the command runtime, while both operations share
    /// the same bounds-aware value path.
    fn emit_silent_int_array_get(
        builder: &mut Builder<'_>,
        array: ValueId,
        index: ValueId,
    ) -> ValueId {
        let tagged = builder
            .emit(
                Op::ArrayGetSilent,
                vec![array, index],
                None,
                IrType::TaggedScalar,
                PhpType::TaggedScalar,
                Ownership::NonHeap,
            )
            .expect("nullable integer array read lowers");
        builder
            .emit(
                Op::Cast,
                vec![tagged],
                Some(Immediate::CastTarget(IrType::I64)),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            )
            .expect("tagged integer result casts to int")
    }

    /// Builds an indexed array `[10, 20, 30]` (ArrayNew + three ArrayPush) reusing
    /// the same array value, then returns `$a[1]` through the import-free silent
    /// getter and integer cast, verifying push writeback and bounded reads.
    #[test]
    fn array_new_push_get_lowers() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(4)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [10_i64, 20, 30] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let idx = b.emit_const_i64(1);
            let g = emit_silent_int_array_get(&mut b, arr, idx);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "20");
        }
    }

    /// Verifies `ArrayLen` reads the element count after three pushes (= 3).
    #[test]
    fn array_len_lowers() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("n".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(4)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [1_i64, 2, 3] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let len = b
                .emit(Op::ArrayLen, vec![arr], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_n", &[]) {
            assert_eq!(o, "3");
        }
    }

    /// Verifies the slot writeback: a zero-capacity array stored in a local slot,
    /// loaded, pushed (forcing a reallocation), then re-loaded from the SAME slot
    /// still reads the pushed element — proving `ArrayPush` mirrors the new pointer
    /// back to the variable's slot, not just the loaded SSA value.
    #[test]
    fn array_push_writes_back_to_slot_after_realloc() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("s".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("a".to_string()),
            IrType::Heap(IrHeapKind::Array),
            PhpType::Array(Box::new(PhpType::Int)),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr0 = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(0)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, arr0);
            let a1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let c = b.emit_const_i64(77);
            let _ = b.emit(
                Op::ArrayPush,
                vec![a1, c],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let a2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let idx = b.emit_const_i64(0);
            let g = emit_silent_int_array_get(&mut b, a2, idx);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_s", &[]) {
            assert_eq!(o, "77");
        }
    }

    /// Verifies `$a[1] = 99` through the full `ArraySet` lowering: an array
    /// `[10, 20, 30]` is stored in a local slot, the element is overwritten via
    /// `Op::ArraySet`, then reloaded from the SAME slot and read back — proving the
    /// setter mutates in place and the returned pointer is mirrored to the slot.
    #[test]
    fn array_set_overwrite_lowers() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("s".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("a".to_string()),
            IrType::Heap(IrHeapKind::Array),
            PhpType::Array(Box::new(PhpType::Int)),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(4)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [10_i64, 20, 30] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.emit_store_local(slot, arr);
            let a1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let idx = b.emit_const_i64(1);
            let val = b.emit_const_i64(99);
            let _ = b.emit(
                Op::ArraySet,
                vec![a1, idx, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let a2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let idx2 = b.emit_const_i64(1);
            let g = emit_silent_int_array_get(&mut b, a2, idx2);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_s", &[]) {
            assert_eq!(o, "99");
        }
    }

    /// Verifies `$a[3] = 77` on a short array extends it via the `ArraySet`
    /// lowering: setting past the end grows + gap-fills, so reloading from the slot
    /// and reading the length yields 4.
    #[test]
    fn array_set_extends_lowers() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("e".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("a".to_string()),
            IrType::Heap(IrHeapKind::Array),
            PhpType::Array(Box::new(PhpType::Int)),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, arr);
            let a1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let idx = b.emit_const_i64(3);
            let val = b.emit_const_i64(77);
            let _ = b.emit(
                Op::ArraySet,
                vec![a1, idx, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let a2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), PhpType::Array(Box::new(PhpType::Int)));
            let len = b
                .emit(Op::ArrayLen, vec![a2], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(len) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_e", &[]) {
            assert_eq!(o, "4");
        }
    }

    /// Builds the int-keyed associative-array type used by the hash lowering tests.
    fn int_hash_type() -> PhpType {
        PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Int),
        }
    }

    /// Emits a silent nullable integer hash read in its canonical tagged form.
    fn emit_hash_get_tagged_int(
        builder: &mut Builder<'_>,
        hash: ValueId,
        key: ValueId,
    ) -> ValueId {
        builder
            .emit(
                Op::HashGetSilent,
                vec![hash, key],
                None,
                IrType::TaggedScalar,
                PhpType::TaggedScalar,
                Ownership::NonHeap,
            )
            .expect("nullable integer hash read")
    }

    /// Emits a silent integer hash read and casts PHP null to zero for legacy
    /// arithmetic-oriented unit fixtures whose key is known to exist.
    fn emit_hash_get_int(builder: &mut Builder<'_>, hash: ValueId, key: ValueId) -> ValueId {
        let tagged = emit_hash_get_tagged_int(builder, hash, key);
        builder
            .emit(
                Op::Cast,
                vec![tagged],
                Some(Immediate::CastTarget(IrType::I64)),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            )
            .expect("integer hash read cast")
    }

    /// Emits a silent boxed boolean hash read, casts it to bool, and releases the
    /// temporary Mixed cell after the scalar result has been materialized.
    fn emit_hash_get_bool(builder: &mut Builder<'_>, hash: ValueId, key: ValueId) -> ValueId {
        let boxed = builder
            .emit(
                Op::HashGetSilent,
                vec![hash, key],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("nullable boolean hash read");
        let value = builder
            .emit(
                Op::Cast,
                vec![boxed],
                Some(Immediate::CastTarget(IrType::I64)),
                IrType::I64,
                PhpType::Bool,
                Ownership::NonHeap,
            )
            .expect("boolean hash read cast");
        let _ = builder.emit(
            Op::Release,
            vec![boxed],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        value
    }

    /// Emits a silent boxed float hash read, casts it to f64, and releases the
    /// temporary Mixed cell after the scalar result has been materialized.
    fn emit_hash_get_float(builder: &mut Builder<'_>, hash: ValueId, key: ValueId) -> ValueId {
        let boxed = builder
            .emit(
                Op::HashGetSilent,
                vec![hash, key],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("nullable float hash read");
        let value = builder
            .emit(
                Op::Cast,
                vec![boxed],
                Some(Immediate::CastTarget(IrType::F64)),
                IrType::F64,
                PhpType::Float,
                Ownership::NonHeap,
            )
            .expect("float hash read cast");
        let _ = builder.emit(
            Op::Release,
            vec![boxed],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        value
    }

    /// Emits a silent boxed string hash read, casts it to an owned string, and
    /// releases the temporary Mixed cell after the copy has been materialized.
    fn emit_hash_get_string(builder: &mut Builder<'_>, hash: ValueId, key: ValueId) -> ValueId {
        let boxed = builder
            .emit(
                Op::HashGetSilent,
                vec![hash, key],
                None,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Owned,
            )
            .expect("nullable string hash read");
        let value = builder
            .emit(
                Op::Cast,
                vec![boxed],
                Some(Immediate::CastTarget(IrType::Str)),
                IrType::Str,
                PhpType::Str,
                Ownership::MaybeOwned,
            )
            .expect("string hash read cast");
        let _ = builder.emit(
            Op::Release,
            vec![boxed],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        value
    }

    /// Verifies `$h[7] = 100; $h[13] = 200; return $h[7];` through the full
    /// `HashNew`/`HashSet`/`HashGet` lowering: a fresh hash is stored in a slot,
    /// two int-keyed entries are inserted (each via a reload from the SAME slot so the
    /// write-back is exercised), then one is read back — proving the runtime stores
    /// and retrieves ordered-map entries through compiled code.
    #[test]
    fn hash_set_get_int_lowers() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("s".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            for (k, v) in [(7_i64, 100_i64), (13, 200)] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::HashSet,
                    vec![h, key, val],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(7);
            let g = emit_hash_get_int(&mut b, h, key);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_s", &[]) {
            assert_eq!(o, "100");
        }
    }

    /// Verifies a silent `HashGet` on an absent key yields the tagged PHP null
    /// representation without colliding with an in-range integer payload.
    #[test]
    fn hash_get_miss_returns_tagged_null() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("m".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(7);
            let val = b.emit_const_i64(100);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let miss = b.emit_const_i64(99);
            let tagged = emit_hash_get_tagged_int(&mut b, h2, miss);
            let is_null = b
                .emit(
                    Op::IsNull,
                    vec![tagged],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .expect("tagged null check");
            b.terminate(Terminator::Return {
                value: Some(is_null),
            });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_m", &[]) {
            assert_eq!(o, "1");
        }
    }

    /// Builds the int-keyed, bool-valued associative-array type used by the
    /// mixed→concrete-storage cast tests (`array<int, bool>`).
    fn bool_hash_type() -> PhpType {
        PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Bool),
        }
    }

    /// Verifies Mixed values cannot be silently narrowed into boolean hash
    /// storage before exact per-tag PHP conversion behavior is implemented.
    #[test]
    fn hash_set_mixed_bool_cast_fails_closed() {
        let assoc = bool_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("c".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            for (k, raw) in [(1_i64, 5_i64), (2, 0)] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                let scalar = b.emit_const_i64(raw);
                let m = b
                    .emit(
                        Op::MixedBox,
                        vec![scalar],
                        None,
                        IrType::Heap(IrHeapKind::Mixed),
                        PhpType::Mixed,
                        Ownership::Owned,
                    )
                    .unwrap();
                let _ = b.emit(
                    Op::HashSet,
                    vec![h, key, m],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h1 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k1 = b.emit_const_i64(1);
            let g1 = emit_hash_get_bool(&mut b, h1, k1);
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k2 = b.emit_const_i64(2);
            let g2 = emit_hash_get_bool(&mut b, h2, k2);
            let ten = b.emit_const_i64(10);
            let scaled = b
                .emit(Op::IMul, vec![g1, ten], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            let sum = b
                .emit(Op::IAdd, vec![scaled, g2], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(sum) });
        }
        module.add_function(f);
        let error = generate(&module, Emit::Executable)
            .expect_err("Mixed-to-bool hash storage must fail capability");
        assert!(
            error
                .to_string()
                .contains("must exactly match concrete storage Bool"),
            "{error}"
        );
    }

    /// Verifies append cannot silently narrow a Mixed cell into boolean hash
    /// storage before exact per-tag PHP conversion behavior is implemented.
    #[test]
    fn hash_append_mixed_bool_cast_fails_closed() {
        let assoc = bool_hash_type();
        let mut module = Module::new(Target::wasm());
        let x = module.data.intern_string("x");
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(1)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let s = b.emit_const_str(x);
            let m = b
                .emit(
                    Op::MixedBox,
                    vec![s],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::HashAppend,
                vec![h, m],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k0 = b.emit_const_i64(0);
            let g = emit_hash_get_bool(&mut b, h2, k0);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        let error = generate(&module, Emit::Executable)
            .expect_err("Mixed-to-bool hash append must fail capability");
        assert!(
            error
                .to_string()
                .contains("must exactly match concrete storage Bool"),
            "{error}"
        );
    }

    /// Verifies overwriting an existing key updates in place and does not grow the
    /// table: `$h[7] = 100; $h[7] = 999; return $h[7];` -> 999. Exercises the
    /// `__rt_hash_set` update-on-match branch through the lowering.
    #[test]
    fn hash_overwrite_updates_in_place() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("o".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            for v in [100_i64, 999] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(7);
                let val = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::HashSet,
                    vec![h, key, val],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(7);
            let g = emit_hash_get_int(&mut b, h, key);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_o", &[]) {
            assert_eq!(o, "999");
        }
    }

    /// Verifies the load-factor resize+rehash path: inserting eight sparse int-keyed
    /// entries into a capacity-2 hash forces `__rt_hash_resize`, then reading one of the
    /// earlier keys back proves the rehash preserved every entry. `$h[i] = i*10` for
    /// i in 1..=8; `return $h[5];` -> 50.
    #[test]
    fn hash_resize_preserves_entries() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("r".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            for i in 1_i64..=8 {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(i);
                let val = b.emit_const_i64(i * 10);
                let _ = b.emit(
                    Op::HashSet,
                    vec![h, key, val],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(5);
            let g = emit_hash_get_int(&mut b, h, key);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_r", &[]) {
            assert_eq!(o, "50");
        }
    }

    /// Verifies a string-keyed, Mixed-valued hash round-trips a string value:
    /// `$h["name"] = "Bob"; echo $h["name"];` -> "Bob". Exercises string-key
    /// materialization (`__rt_hash_normalize_key` keeps "name" a string key), a borrowed
    /// string value persisted by `__rt_hash_set`, and a box-on-read Mixed result echoed
    /// through the Mixed writer.
    #[test]
    fn hash_string_key_mixed_value_echoes() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        };
        let mut module = Module::new(Target::wasm());
        let name = module.data.intern_string("name");
        let bob = module.data.intern_string("Bob");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(name);
            let val = b.emit_const_str(bob);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key2 = b.emit_const_str(name);
            let g = b
                .emit(
                    Op::HashGetSilent,
                    vec![h2, key2],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::MaybeOwned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "Bob");
        }
    }

    /// Verifies an integer-like string key normalizes to the same int key:
    /// `$h["7"] = 100; return $h[7];` -> 100. The string key "7" and the int key 7 must
    /// hash and compare equal — `__rt_hash_normalize_key` collapses "7" to int 7.
    #[test]
    fn hash_intlike_string_key_normalizes() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        };
        let mut module = Module::new(Target::wasm());
        let seven = module.data.intern_string("7");
        let mut f = Function::new("n".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(seven); // string key "7"
            let val = b.emit_const_i64(100);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let ikey = b.emit_const_i64(7); // int key 7 — must collide with "7"
            let g = emit_hash_get_int(&mut b, h2, ikey);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_n", &[]) {
            assert_eq!(o, "100");
        }
    }

    /// Verifies a Mixed-valued hash read of an absent string key boxes to PHP null,
    /// which echoes as the empty string: `$h["a"] = "x"; echo $h["b"];` -> "". The miss
    /// path returns tag 8, so `__rt_mixed_from_value` produces a null cell.
    #[test]
    fn hash_mixed_read_miss_echoes_empty() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        };
        let mut module = Module::new(Target::wasm());
        let a = module.data.intern_string("a");
        let x = module.data.intern_string("x");
        let bkey = module.data.intern_string("b");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(a);
            let val = b.emit_const_str(x);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let miss = b.emit_const_str(bkey);
            let g = b
                .emit(
                    Op::HashGetSilent,
                    vec![h2, miss],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::MaybeOwned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "");
        }
    }

    /// Verifies a string-keyed, string-valued hash round-trips through the owned-copy
    /// read path: `$h["k"] = "val"; echo $h["k"];` -> "val". The read returns a value the
    /// EIR marks `MaybeOwned`, so the lowering persists an owned copy via
    /// `__rt_str_persist` rather than aliasing the hash's stored reference.
    #[test]
    fn hash_string_value_owned_read_echoes() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Str),
        };
        let mut module = Module::new(Target::wasm());
        let k = module.data.intern_string("k");
        let v = module.data.intern_string("val");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(k);
            let val = b.emit_const_str(v);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key2 = b.emit_const_str(k);
            let g = emit_hash_get_string(&mut b, h2, key2);
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "val");
        }
    }

    /// Verifies a hash whose values are indexed arrays preserves exact pointer
    /// storage with `array|null` metadata: the hit is non-null and the miss is
    /// null without boxing away the container representation.
    #[test]
    fn hash_array_value_container_read() {
        let inner = PhpType::Array(Box::new(PhpType::Int));
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(inner.clone()),
        };
        let mut module = Module::new(Target::wasm());
        let a = module.data.intern_string("a");
        let mut f = Function::new("c".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(
                    Op::HashNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Hash),
                    assoc.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, hash);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    inner.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [10_i64, 20] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(a);
            let _ = b.emit(
                Op::HashSet,
                vec![h, key, arr],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let h2 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key2 = b.emit_const_str(a);
            let hit = b
                .emit(
                    Op::HashGetSilent,
                    vec![h2, key2],
                    None,
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Union(vec![inner.clone(), PhpType::Void]),
                    Ownership::MaybeOwned,
                )
                .unwrap();
            let hit_is_null = b
                .emit(
                    Op::IsNull,
                    vec![hit],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap();
            let h3 = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let missing_key = b.emit_const_str(module.data.intern_string("missing"));
            let missing = b
                .emit(
                    Op::HashGetSilent,
                    vec![h3, missing_key],
                    None,
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Union(vec![inner.clone(), PhpType::Void]),
                    Ownership::MaybeOwned,
                )
                .unwrap();
            let missing_is_null = b
                .emit(
                    Op::IsNull,
                    vec![missing],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap();
            let ten = b.emit_const_i64(10);
            let weighted_hit = b
                .emit(
                    Op::IMul,
                    vec![hit_is_null, ten],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let result = b
                .emit(
                    Op::IAdd,
                    vec![weighted_hit, missing_is_null],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            b.terminate(Terminator::Return {
                value: Some(result),
            });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_c", &[]) {
            assert_eq!(o, "1");
        }
    }

    /// Pushes a string literal into a string array, reads it back via ArrayGet,
    /// and echoes it — exercising `__rt_array_push_str` (persist),
    /// `__rt_array_get_mixed_str`, and `__rt_mixed_write_stdout` through the full lowering.
    #[test]
    fn string_array_push_get_echo_lowers() {
        let mut module = Module::new(Target::wasm());
        let hello = module.data.intern_string("hello");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Str)),
                    Ownership::Owned,
                )
                .unwrap();
            let lit = b.emit_const_str(hello);
            let _ = b.emit(
                Op::ArrayPush,
                vec![arr, lit],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let idx = b.emit_const_i64(0);
            let g = b
                .emit(
                    Op::ArrayGet,
                    vec![arr, idx],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::Release,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "hello");
        }
    }

    /// Verifies `echo $argv[1]` reads the first command-line argument: `$argv` is
    /// built from WASI `args_get` into an indexed string array, indexed, and echoed.
    #[test]
    fn argv_index_one_echoes_first_arg() {
        let mut module = Module::new(Target::wasm());
        let argv_name = module.data.intern_global_name("argv");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let argv = b
                .emit(
                    Op::LoadGlobal,
                    Vec::new(),
                    Some(Immediate::GlobalName(argv_name)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Str)),
                    Ownership::Owned,
                )
                .unwrap();
            let idx = b.emit_const_i64(1);
            let g = b
                .emit(
                    Op::ArrayGet,
                    vec![argv, idx],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let _ = b.emit(
                Op::Release,
                vec![g],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        // script + ["foo","bar"]; $argv[1] is the first user argument "foo".
        if let Some(o) = run_main_with_args(&module, &["foo", "bar"]) {
            assert_eq!(o, "foo");
        }
    }

    // ----- P5c-4: Mixed boxing (MixedBox + echo of a Mixed value) -----

    /// Helper: builds a `main` that boxes one operand value into a Mixed cell and
    /// echoes it. `build` returns the value to box.
    fn box_and_echo_module(build: impl FnOnce(&mut Builder) -> ValueId) -> Module {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = build(&mut b);
            let m = b
                .emit(
                    Op::MixedBox,
                    vec![v],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![m],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        module
    }

    /// Boxing an int and echoing the Mixed value prints the decimal integer.
    #[test]
    fn mixed_box_int_echoes() {
        let m = box_and_echo_module(|b| b.emit_const_i64(42));
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "42");
        }
    }

    /// Boxing a string (persisted into the cell) and echoing prints the bytes.
    #[test]
    fn mixed_box_string_echoes() {
        let mut module = Module::new(Target::wasm());
        let yo = module.data.intern_string("yo");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let v = b.emit_const_str(yo);
            let m = b
                .emit(Op::MixedBox, vec![v], None, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, Ownership::Owned)
                .unwrap();
            let _ = b.emit(Op::EchoValue, vec![m], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "yo");
        }
    }

    /// Boxing a `true` bool and echoing prints "1" (PHP bool echo semantics).
    #[test]
    fn mixed_box_bool_echoes() {
        let m = box_and_echo_module(|b| b.emit_const_bool(true));
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "1");
        }
    }

    // ----- P5c-5: foreach over an indexed array -----

    /// Builds `foreach ([10,20,30] as $v) echo $v;` as the canonical foreach CFG
    /// (entry builds the array + IterStart; a header runs IterNext into a CondBr; a
    /// body reads IterCurrentValue as a Mixed and echoes it; an exit returns). The
    /// concatenated output is "102030".
    #[test]
    fn foreach_echoes_indexed_int_array() {
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            let header = b.create_named_block("header", Vec::new());
            let body = b.create_named_block("body", Vec::new());
            let exit = b.create_named_block("exit", Vec::new());
            b.set_entry(entry);

            b.position_at_end(entry);
            let arr = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(3)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .unwrap();
            for v in [10_i64, 20, 30] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![arr, c],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let iter = b
                .emit(
                    Op::IterStart,
                    vec![arr],
                    None,
                    IrType::Heap(IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::Borrowed,
                )
                .unwrap();
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(header);
            let has_next = b
                .emit(Op::IterNext, vec![iter], None, IrType::I64, PhpType::Bool, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::CondBr {
                cond: has_next,
                then_target: body,
                then_args: Vec::new(),
                else_target: exit,
                else_args: Vec::new(),
            });

            b.position_at_end(body);
            let val = b
                .emit(
                    Op::IterCurrentValue,
                    vec![iter],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![val],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            b.position_at_end(exit);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "102030");
        }
    }

    /// Verifies iterator lowering is independent of EIR block storage order.
    ///
    /// Inlined calls can create the loop header before the later continuation
    /// block containing `IterStart`; the backend must reserve iterator locals in
    /// a prepass rather than relying on the order block bodies are emitted.
    #[test]
    fn foreach_iter_start_may_follow_loop_header_in_block_storage() {
        let mut module = Module::new(Target::wasm());
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let header = builder.create_named_block("header", Vec::new());
            let body = builder.create_named_block("body", Vec::new());
            let exit = builder.create_named_block("exit", Vec::new());
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);

            builder.position_at_end(entry);
            let array = builder
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(2)),
                    IrType::Heap(IrHeapKind::Array),
                    PhpType::Array(Box::new(PhpType::Int)),
                    Ownership::Owned,
                )
                .expect("array allocation produces a value");
            for value in [4_i64, 5] {
                let value = builder.emit_const_i64(value);
                let _ = builder.emit(
                    Op::ArrayPush,
                    vec![array, value],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let iterator = builder
                .emit(
                    Op::IterStart,
                    vec![array],
                    None,
                    IrType::Heap(IrHeapKind::Iterable),
                    PhpType::Iterable,
                    Ownership::Borrowed,
                )
                .expect("iterator start produces a value");
            builder.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            builder.position_at_end(header);
            let has_next = builder
                .emit(
                    Op::IterNext,
                    vec![iterator],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .expect("iterator next produces a condition");
            builder.terminate(Terminator::CondBr {
                cond: has_next,
                then_target: body,
                then_args: Vec::new(),
                else_target: exit,
                else_args: Vec::new(),
            });

            builder.position_at_end(body);
            let current = builder
                .emit(
                    Op::IterCurrentValue,
                    vec![iterator],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .expect("iterator current value produces an integer");
            let _ = builder.emit(
                Op::EchoValue,
                vec![current],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Br {
                target: header,
                args: Vec::new(),
            });

            builder.position_at_end(exit);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(function);
        if let Some(output) = run_main(&module) {
            assert_eq!(output, "45");
        }
    }

    // ----- P5d-3: foreach over an associative hash -----

    /// Emits the canonical foreach loop CFG (entry already positioned with `hash` built
    /// and three string keys inserted) that walks `hash`, emits `op` (IterCurrentKey or
    /// IterCurrentValue) as a Mixed in the body, and echoes it. Shared by the hash-foreach
    /// tests so each only differs in what it inserts and which current-op it reads.
    fn emit_hash_foreach_loop(b: &mut Builder, hash: ValueId, op: Op) {
        let header = b.create_named_block("header", Vec::new());
        let body = b.create_named_block("body", Vec::new());
        let exit = b.create_named_block("exit", Vec::new());
        let iter = b
            .emit(
                Op::IterStart,
                vec![hash],
                None,
                IrType::Heap(IrHeapKind::Iterable),
                PhpType::Iterable,
                Ownership::Borrowed,
            )
            .unwrap();
        b.terminate(Terminator::Br { target: header, args: Vec::new() });

        b.position_at_end(header);
        let has_next = b
            .emit(Op::IterNext, vec![iter], None, IrType::I64, PhpType::Bool, Ownership::NonHeap)
            .unwrap();
        b.terminate(Terminator::CondBr {
            cond: has_next,
            then_target: body,
            then_args: Vec::new(),
            else_target: exit,
            else_args: Vec::new(),
        });

        b.position_at_end(body);
        let cur = b
            .emit(op, vec![iter], None, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, Ownership::Owned)
            .unwrap();
        let _ = b.emit(Op::EchoValue, vec![cur], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
        b.terminate(Terminator::Br { target: header, args: Vec::new() });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: None });
    }

    /// `foreach (["a"=>10, "b"=>20, "c"=>30] as $v) echo $v;` -> "102030". Exercises the
    /// hash iterator advancing in insertion order and the scalar-through-Mixed box-on-read
    /// value path (`IterCurrentValue`, tag 0).
    #[test]
    fn foreach_hash_int_values() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        };
        let mut module = Module::new(Target::wasm());
        let keys: Vec<_> = ["a", "b", "c"].iter().map(|s| module.data.intern_string(s)).collect();
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (i, &k) in keys.iter().enumerate() {
                let key = b.emit_const_str(k);
                let val = b.emit_const_i64(((i as i64) + 1) * 10);
                let _ = b.emit(Op::HashSet, vec![hash, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            emit_hash_foreach_loop(&mut b, hash, Op::IterCurrentValue);
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "102030");
        }
    }

    /// `foreach (["a"=>"x", "b"=>"y", "c"=>"z"] as $k => $v) echo $k;` -> "abc". Exercises
    /// the string-key box-on-read path (`IterCurrentKey`) over the insertion-order walk.
    #[test]
    fn foreach_hash_string_keys() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Str),
        };
        let mut module = Module::new(Target::wasm());
        let keys: Vec<_> = ["a", "b", "c"].iter().map(|s| module.data.intern_string(s)).collect();
        let vals: Vec<_> = ["x", "y", "z"].iter().map(|s| module.data.intern_string(s)).collect();
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (&k, &v) in keys.iter().zip(vals.iter()) {
                let key = b.emit_const_str(k);
                let val = b.emit_const_str(v);
                let _ = b.emit(Op::HashSet, vec![hash, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            emit_hash_foreach_loop(&mut b, hash, Op::IterCurrentKey);
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "abc");
        }
    }

    /// `foreach (["a"=>"x", "b"=>"y", "c"=>"z"] as $v) echo $v;` -> "xyz". Exercises the
    /// string-value persist path through box-on-read (`IterCurrentValue`, tag 1).
    #[test]
    fn foreach_hash_string_values() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Str),
        };
        let mut module = Module::new(Target::wasm());
        let keys: Vec<_> = ["a", "b", "c"].iter().map(|s| module.data.intern_string(s)).collect();
        let vals: Vec<_> = ["x", "y", "z"].iter().map(|s| module.data.intern_string(s)).collect();
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (&k, &v) in keys.iter().zip(vals.iter()) {
                let key = b.emit_const_str(k);
                let val = b.emit_const_str(v);
                let _ = b.emit(Op::HashSet, vec![hash, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            emit_hash_foreach_loop(&mut b, hash, Op::IterCurrentValue);
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "xyz");
        }
    }

    /// `$h[] = 10; $h[] = 20; $h[] = 30; return $h[2];` -> "30" through `Op::HashAppend`.
    /// The hash lives in a PHP slot and is reloaded before each append, exercising the
    /// persisted next-int-key state AND the append write-back to the source slot. Reading
    /// key 2 proves the three appends landed at sequential integer keys 0, 1, 2.
    #[test]
    fn hash_append_assigns_sequential_int_keys() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(2)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot, hash);
            for v in [10_i64, 20, 30] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashAppend, vec![h, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_i64(2);
            let g = emit_hash_get_int(&mut b, h, key);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "30");
        }
    }

    /// `$h[5] = 500; $h[] = 7; return $h[6];` -> "7" through `Op::HashAppend`. The append
    /// key is the persisted next-free integer key after explicit key 5, NOT the entry
    /// count, proving the backend matches PHP/native semantics through compiled code.
    #[test]
    fn hash_append_after_explicit_key_uses_max_plus_one() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("b".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot, hash);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key5 = b.emit_const_i64(5);
            let val500 = b.emit_const_i64(500);
            let _ = b.emit(Op::HashSet, vec![h, key5, val500], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let val7 = b.emit_const_i64(7);
            let _ = b.emit(Op::HashAppend, vec![h, val7], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key6 = b.emit_const_i64(6);
            let g = emit_hash_get_int(&mut b, h, key6);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_b", &[]) {
            assert_eq!(o, "7");
        }
    }

    /// `$a = [1=>10, 2=>20]; $b = [2=>99, 3=>30]; return ($a + $b)[2];` -> "20" through
    /// `Op::HashUnion`. The left operand wins on the shared key 2, proving the union
    /// lowering produces a working left-wins merge through compiled code.
    #[test]
    fn hash_union_left_wins_lowers() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("c".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (k, v) in [(1_i64, 10_i64), (2, 20)] {
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![a, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let bb = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (k, v) in [(2_i64, 99_i64), (3, 30)] {
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![bb, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let u = b
                .emit(Op::HashUnion, vec![a, bb], None, IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            let key = b.emit_const_i64(2);
            let g = emit_hash_get_int(&mut b, u, key);
            b.terminate(Terminator::Return { value: Some(g) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_c", &[]) {
            assert_eq!(o, "20");
        }
    }

    /// The counted walk the EIR generates for an array spread: `for (i = 0; i < len(a); i++)`
    /// summing `a[i]`, whose read is typed `int` rather than `?int`.
    ///
    /// A raw i64 has no null to answer a miss with, so that shape is only lowerable because the
    /// bound test in front of it proves the read always hits. The test builds the loop twice: once
    /// as the EIR writes it, and once with the comparison flipped to `Sle` — one operator, and the
    /// last iteration reads `a[len]`. The second must be REFUSED, or the proof is not a proof.
    #[test]
    fn counted_walk_reads_an_int_element_at_its_own_width() {
        let elements = PhpType::Array(Box::new(PhpType::Int));
        let build = |predicate: CmpPredicate| {
            let mut module = Module::new(Target::wasm());
            let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
            function.flags.is_main = true;
            {
                let mut b = Builder::new(&mut function);
                let entry = b.create_named_block("entry", Vec::new());
                let header = b.create_named_block(
                    "walk.next",
                    vec![(IrType::I64, PhpType::Int), (IrType::I64, PhpType::Int)],
                );
                let body = b.create_named_block("walk.body", Vec::new());
                let exit = b.create_named_block(
                    "walk.exit",
                    vec![(IrType::I64, PhpType::Int)],
                );
                b.set_entry(entry);

                b.position_at_end(entry);
                let array = b
                    .emit(
                        Op::ArrayNew,
                        Vec::new(),
                        Some(Immediate::Capacity(3)),
                        IrType::Heap(IrHeapKind::Array),
                        elements.clone(),
                        Ownership::Owned,
                    )
                    .unwrap();
                for value in [11_i64, 22, 33] {
                    let value = b.emit_const_i64(value);
                    let _ = b.emit(
                        Op::ArrayPush,
                        vec![array, value],
                        None,
                        IrType::Void,
                        PhpType::Void,
                        Ownership::NonHeap,
                    );
                }
                let length = b
                    .emit(
                        Op::ArrayLen,
                        vec![array],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let zero = b.emit_const_i64(0);
                b.terminate(Terminator::Br {
                    target: header,
                    args: vec![zero, zero],
                });

                b.position_at_end(header);
                let index = b.block_param(header, 0);
                let total = b.block_param(header, 1);
                let more = b
                    .emit(
                        Op::ICmp,
                        vec![index, length],
                        Some(Immediate::CmpPredicate(predicate)),
                        IrType::I64,
                        PhpType::Bool,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                b.terminate(Terminator::CondBr {
                    cond: more,
                    then_target: body,
                    then_args: Vec::new(),
                    else_target: exit,
                    else_args: vec![total],
                });

                b.position_at_end(body);
                let element = b
                    .emit(
                        Op::ArrayGet,
                        vec![array, index],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let running = b
                    .emit(
                        Op::IAdd,
                        vec![total, element],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                let one = b.emit_const_i64(1);
                let next = b
                    .emit(
                        Op::IAdd,
                        vec![index, one],
                        None,
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                    )
                    .unwrap();
                b.terminate(Terminator::Br {
                    target: header,
                    args: vec![next, running],
                });

                b.position_at_end(exit);
                let sum = b.block_param(exit, 0);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![sum],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                b.terminate(Terminator::Return { value: None });
            }
            module.add_function(function);
            module
        };

        let refusal = generate(&build(CmpPredicate::Sle), Emit::Executable)
            .expect_err("a read past the length must not lower at the element's own width");
        assert!(
            refusal.to_string().contains("cannot lower into"),
            "unexpected refusal: {refusal}"
        );
        if let Some(out) = run_main(&build(CmpPredicate::Slt)) {
            assert_eq!(out, "66");
        }
    }

    /// `[...$a, ...$b]` where `$a = [5 => 10, 2 => 20]` and `$b = [7 => 30]`, read back at key 2.
    ///
    /// Every source key here is an INTEGER, so PHP discards all three and renumbers them 0, 1, 2
    /// in source order — measured on php-src 8.5.6 before this was written. Key 2 therefore holds
    /// `$b`'s only value, 30, and a backend that preserved the source keys would answer 20 (the
    /// value `$a` stored at 2) instead. That is the whole point of `Op::HashSpread` over
    /// `Op::HashUnion`, which preserves keys and lets the LEFT win.
    #[test]
    fn hash_spread_renumbers_int_keys() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("c".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let fresh_hash = |b: &mut Builder, entries: &[(i64, i64)]| {
                let hash = b
                    .emit(
                        Op::HashNew,
                        Vec::new(),
                        Some(Immediate::Capacity(8)),
                        IrType::Heap(IrHeapKind::Hash),
                        assoc.clone(),
                        Ownership::Owned,
                    )
                    .unwrap();
                for (key, value) in entries {
                    let key = b.emit_const_i64(*key);
                    let value = b.emit_const_i64(*value);
                    let _ = b.emit(
                        Op::HashSet,
                        vec![hash, key, value],
                        None,
                        IrType::Void,
                        PhpType::Void,
                        Ownership::NonHeap,
                    );
                }
                hash
            };
            let left = fresh_hash(&mut b, &[(5, 10), (2, 20)]);
            let right = fresh_hash(&mut b, &[(7, 30)]);
            let merged = fresh_hash(&mut b, &[]);
            for source in [left, right] {
                let _ = b.emit(
                    Op::HashSpread,
                    vec![merged, source],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let key = b.emit_const_i64(2);
            let got = emit_hash_get_int(&mut b, merged, key);
            b.terminate(Terminator::Return { value: Some(got) });
        }
        module.add_function(f);
        if let Some(out) = invoke(&module, "fn_c", &[]) {
            assert_eq!(out, "30");
        }
    }

    /// `foreach (["a"=>"x"] + ["b"=>"y"] as $v) echo $v;` -> "xy" through `Op::HashUnion`.
    /// Exercises a string-keyed/string-valued union whose merged result is iterated in
    /// insertion order (left entries first, then the right operand's new keys), proving the
    /// union result is a well-formed iterable hash with persisted string children.
    #[test]
    fn hash_union_foreach_echoes_merged() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Str),
        };
        let mut module = Module::new(Target::wasm());
        let ak = module.data.intern_string("a");
        let av = module.data.intern_string("x");
        let bk = module.data.intern_string("b");
        let bv = module.data.intern_string("y");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            let akey = b.emit_const_str(ak);
            let aval = b.emit_const_str(av);
            let _ = b.emit(Op::HashSet, vec![a, akey, aval], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let bb = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            let bkey = b.emit_const_str(bk);
            let bval = b.emit_const_str(bv);
            let _ = b.emit(Op::HashSet, vec![bb, bkey, bval], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let u = b
                .emit(Op::HashUnion, vec![a, bb], None, IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            emit_hash_foreach_loop(&mut b, u, Op::IterCurrentValue);
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "xy");
        }
    }

    /// `[10,20] + [99,88,77]` through `Op::ArrayUnion`. The left elements are preserved and
    /// only the right tail at index >= 2 is appended, yielding `[10,20,77]`. Returns
    /// `u[0]*100 + u[2]` = 10*100 + 77 = 1077, proving the indexed-union lowering produces a
    /// working left-wins, tail-append result through compiled code.
    #[test]
    fn array_union_lowers() {
        let elem = PhpType::Array(Box::new(PhpType::Int));
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b
                .emit(Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(4)), IrType::Heap(IrHeapKind::Array), elem.clone(), Ownership::Owned)
                .unwrap();
            for v in [10_i64, 20] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(Op::ArrayPush, vec![a, c], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let bb = b
                .emit(Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(4)), IrType::Heap(IrHeapKind::Array), elem.clone(), Ownership::Owned)
                .unwrap();
            for v in [99_i64, 88, 77] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(Op::ArrayPush, vec![bb, c], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let u = b
                .emit(Op::ArrayUnion, vec![a, bb], None, IrType::Heap(IrHeapKind::Array), elem.clone(), Ownership::Owned)
                .unwrap();
            let i0 = b.emit_const_i64(0);
            let g0 = emit_silent_int_array_get(&mut b, u, i0);
            let i2 = b.emit_const_i64(2);
            let g2 = emit_silent_int_array_get(&mut b, u, i2);
            let hundred = b.emit_const_i64(100);
            let g0x = b.emit(Op::IMul, vec![g0, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![g0x, g2], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "1077");
        }
    }

    /// `[10,20] + [1=>99, 5=>30]` through `Op::ArrayHashUnion`. The left indexed positions
    /// promote to integer keys (0:10, 1:20); key 1 wins over the right's `1=>99`, and the
    /// right's new key `5=>30` is merged. Returns `get(1)*100 + get(5)` = 20*100 + 30 = 2030,
    /// proving the cross-representation lowering yields a usable left-wins hash result.
    #[test]
    fn array_hash_union_lowers() {
        let elem = PhpType::Array(Box::new(PhpType::Int));
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b
                .emit(Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(4)), IrType::Heap(IrHeapKind::Array), elem.clone(), Ownership::Owned)
                .unwrap();
            for v in [10_i64, 20] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(Op::ArrayPush, vec![a, c], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let bb = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (k, v) in [(1_i64, 99_i64), (5, 30)] {
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![bb, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let u = b
                .emit(Op::ArrayHashUnion, vec![a, bb], None, IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            let k1 = b.emit_const_i64(1);
            let g1 = emit_hash_get_int(&mut b, u, k1);
            let k5 = b.emit_const_i64(5);
            let g5 = emit_hash_get_int(&mut b, u, k5);
            let hundred = b.emit_const_i64(100);
            let g1x = b.emit(Op::IMul, vec![g1, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![g1x, g5], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "2030");
        }
    }

    /// `[0=>10, 5=>50] + [99,88,77]` through `Op::HashArrayUnion`. The result clones the left
    /// hash; key 0 wins over the right's index 0 (99), and the right's missing positions
    /// `1=>88` and `2=>77` are appended under their integer keys. Returns `get(0)*100 + get(2)`
    /// = 10*100 + 77 = 1077, proving the cross-representation lowering yields a usable result.
    #[test]
    fn hash_array_union_lowers() {
        let elem = PhpType::Array(Box::new(PhpType::Int));
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let a = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            for (k, v) in [(0_i64, 10_i64), (5, 50)] {
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![a, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let bb = b
                .emit(Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(4)), IrType::Heap(IrHeapKind::Array), elem.clone(), Ownership::Owned)
                .unwrap();
            for v in [99_i64, 88, 77] {
                let c = b.emit_const_i64(v);
                let _ = b.emit(Op::ArrayPush, vec![bb, c], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let u = b
                .emit(Op::HashArrayUnion, vec![a, bb], None, IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            let k0 = b.emit_const_i64(0);
            let g0 = emit_hash_get_int(&mut b, u, k0);
            let k2 = b.emit_const_i64(2);
            let g2 = emit_hash_get_int(&mut b, u, k2);
            let hundred = b.emit_const_i64(100);
            let g0x = b.emit(Op::IMul, vec![g0, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![g0x, g2], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "1077");
        }
    }

    /// `$h[1]=10; $h[2]=20; $h[3]=30; unset($h[2]);` then
    /// `return missing($h[2])*10000 + $h[1]*100 + $h[3];` -> "11030" through `Op::HashUnset`.
    /// The hash lives in a PHP slot reloaded before the unset and each read, exercising the
    /// removal write-back to the source slot: key 2 now reads the backend's internal
    /// missing-value sentinel while keys 1 and 3 still resolve. The test compares the
    /// raw sentinel with `ICmp`; `IsNull(Int)` must remain false for every valid PHP int.
    #[test]
    fn hash_unset_removes_element_lowers() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot, hash);
            for (k, v) in [(1_i64, 10_i64), (2, 20), (3, 30)] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![h, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key2 = b.emit_const_i64(2);
            let _ = b.emit(Op::HashUnset, vec![h, key2], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k1 = b.emit_const_i64(1);
            let g1 = emit_hash_get_int(&mut b, h, k1);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k3 = b.emit_const_i64(3);
            let g3 = emit_hash_get_int(&mut b, h, k3);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let k2 = b.emit_const_i64(2);
            let g2 = emit_hash_get_tagged_int(&mut b, h, k2);
            let removed = b.emit(
                Op::IsNull,
                vec![g2],
                None,
                IrType::I64,
                PhpType::Bool,
                Ownership::NonHeap,
            ).unwrap();
            let ten_k = b.emit_const_i64(10000);
            let removed_x = b.emit(Op::IMul, vec![removed, ten_k], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let hundred = b.emit_const_i64(100);
            let g1x = b.emit(Op::IMul, vec![g1, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let sum = b.emit(Op::IAdd, vec![removed_x, g1x], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![sum, g3], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "11030");
        }
    }

    /// `$h = [1=>10, 2=>20]; isset($h[1]) * 100 + isset($h[9]) * 10 + array_key_exists(2, $h)`
    /// -> "101" through `Op::HashIsset` and `RuntimeFnId::ArrayKeyExists`.
    ///
    /// Both questions share one probe of `__rt_hash_get`, so this proves the two answers stay
    /// distinct: present keys report 1, an absent key reports 0 on both. The null-value case,
    /// where the two answers DIVERGE, is measured against php-src's own bytes in
    /// `codegen::cli::test_cli_wasm_assoc_foreach_and_key_tests_match_php`.
    #[test]
    fn hash_isset_and_array_key_exists_lower() {
        let assoc = int_hash_type();
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot, hash);
            for (k, v) in [(1_i64, 10_i64), (2, 20)] {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                let val = b.emit_const_i64(v);
                let _ = b.emit(Op::HashSet, vec![h, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let isset_of = |b: &mut Builder<'_>, k: i64| {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_i64(k);
                b.emit(Op::HashIsset, vec![h, key], None, IrType::I64, PhpType::Bool, Ownership::NonHeap)
                    .unwrap()
            };
            let present = isset_of(&mut b, 1);
            let absent = isset_of(&mut b, 9);

            let key2 = b.emit_const_i64(2);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let exists = b
                .emit(
                    Op::RuntimeCall,
                    vec![key2, h],
                    Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                        crate::ir::RuntimeFnId::ArrayKeyExists,
                    ))),
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap();

            let hundred = b.emit_const_i64(100);
            let ten = b.emit_const_i64(10);
            let a = b.emit(Op::IMul, vec![present, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let c = b.emit(Op::IMul, vec![absent, ten], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let sum = b.emit(Op::IAdd, vec![a, c], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![sum, exists], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "101");
        }
    }

    /// A NULLABLE scalar property's descriptor byte says "no pointer here", and the release
    /// walk therefore leaves its payload alone.
    ///
    /// This is the byte, not the behaviour, because the behaviour is silent until the payload
    /// happens to look like a heap address: `public ?int $v = null;` written `70000 + $i` on a
    /// fresh object per iteration ran fine to 20000 and HUNG at 60000, when a payload landed
    /// inside the live heap window, was freed as if it were a block, and turned the free list
    /// into a cycle the next allocation's first-fit search walked forever. Nothing about the
    /// program said so; memory stayed at three pages.
    ///
    /// The cause was reading the DECLARED type — `?int` is a `Union`, which the boxed arm
    /// claims — instead of the storage one. So what this pins is that the tagged slot's byte
    /// differs from the boxed slot's, and that it is outside the set the walk releases.
    #[test]
    fn a_nullable_scalar_property_is_not_tagged_as_a_pointer_slot() {
        let boxed = super::objects::gc_desc_tag_for_test(&PhpType::Mixed);
        let tagged = super::objects::gc_desc_tag_for_test(&PhpType::TaggedScalar);
        let nullable_int = super::objects::gc_desc_tag_for_test(&PhpType::Union(vec![
            PhpType::Int,
            PhpType::Void,
        ]));

        assert_ne!(
            tagged, boxed,
            "a pair and a cell are different storage and must not share a descriptor byte"
        );
        assert_eq!(
            nullable_int, tagged,
            "`?int` is the tagged pair, whatever the declared type spells it as"
        );
        // The set `__rt_decref_object` releases, stated here so the two cannot drift apart
        // without this failing.
        let released = |tag: u8| tag == 1 || (4..=7).contains(&tag);
        assert!(!released(tagged), "the walk must leave a payload alone");
        assert!(released(boxed), "and must still release a cell");
    }

    /// `clone` gives the copy its own STRING bytes, which is the one property kind that
    /// cannot be shared on this target.
    ///
    /// A string here is copy-on-acquire, not refcounted: `__rt_decref_any` frees a kind-1
    /// block outright. So two objects naming one buffer is not a shared owner, it is a
    /// dangling pointer as soon as either of them is written — which is what the mutation
    /// below forces. An object or array property is shared on purpose, and those are covered
    /// end to end by `codegen::cli::test_cli_wasm_clone_matches_php`.
    #[test]
    fn clone_gives_the_copy_its_own_string_bytes() {
        assert!(super::capability::op_is_supported(Op::ObjectCloneShallow));

        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name("N");
        let name_prop = module.data.intern_string("name");
        let first_text = module.data.intern_string("first");
        let second_text = module.data.intern_string("second");
        module.class_infos.insert(
            "N".to_string(),
            test_class_info(1, vec![("name".to_string(), PhpType::Str)], vec![None], false),
        );
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);

            let original = emit_object_new(&mut b, "N", class_data);
            let first = b.emit_const_str(first_text);
            emit_prop_set(&mut b, original, name_prop, first);

            let copy = b
                .emit(
                    Op::ObjectCloneShallow,
                    vec![original],
                    Some(Immediate::Data(class_data)),
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object("N".to_string()),
                    Ownership::Owned,
                )
                .expect("clone lowers");
            // Writing the copy releases whatever its slot held. A SHARED buffer is freed
            // right here, and the original then reads a block the allocator has handed back.
            let second = b.emit_const_str(second_text);
            emit_prop_set(&mut b, copy, name_prop, second);

            for object in [original, copy] {
                let read = emit_prop_get(&mut b, object, name_prop, IrType::Str, PhpType::Str);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![read],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "firstsecond", "the copy's write must not reach the original");
        }
    }

    /// `PHP_INT_MAX <=> PHP_INT_MAX - 1` through `Op::Spaceship`, which is the case that
    /// proves the two longs were NOT converted to doubles first.
    ///
    /// Both values round to the same f64, so a double comparison answers 0 where php answers
    /// 1. Nothing smaller distinguishes the two lowerings.
    #[test]
    fn spaceship_of_two_longs_compares_them_as_longs() {
        assert!(super::capability::op_is_supported(Op::Spaceship));

        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let max = b.emit_const_i64(i64::MAX);
            let less = b.emit_const_i64(i64::MAX - 1);
            let order = b
                .emit(
                    Op::Spaceship,
                    vec![max, less],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            // Shift the -1/0/1 into 0/1/2 so the printed digit names the answer without a sign.
            let one = b.emit_const_i64(1);
            let shifted = b
                .emit(Op::IAdd, vec![order, one], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                .unwrap();
            b.terminate(Terminator::Return { value: Some(shifted) });
        }
        module.add_function(f);
        // The three-way helpers live in the COMMAND runtime, which only a main-bearing module
        // gets — the same condition a real program meets. A command module exports `_start`
        // alone, so `main` calls `a()` and echoes the answer rather than invoking it from the
        // host (which found no `a` export and printed nothing).
        let call_name = module.data.intern_function_name("a");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let answer = b
                .emit(
                    Op::Call,
                    Vec::new(),
                    Some(Immediate::Data(call_name)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
            let _ = b.emit(
                Op::EchoValue,
                vec![answer],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "2", "greater, which a double comparison would call equal");
        }
    }

    /// `isset($a[$i])` over an INDEXED array, through `Op::ArrayIsset`, at every boundary the
    /// answer turns on: in range, one past the end, and negative.
    ///
    /// An `array<int>` cannot hold a null, so for this storage the whole question is the
    /// bounds check — which is what makes the helper's fast path the common one. The null
    /// half of `isset` lives in the Mixed-cell storage and is measured against php-src by
    /// `codegen::cli::test_cli_wasm_indexed_isset_matches_php`.
    #[test]
    fn array_isset_answers_the_bounds_question() {
        assert!(super::capability::op_is_supported(Op::ArrayIsset));

        let ints = PhpType::Array(Box::new(PhpType::Int));
        let mut module = Module::new(Target::wasm());
        let mut f = Function::new("a".to_string(), IrType::I64, PhpType::Int);
        let slot = f.add_local(
            Some("a".to_string()),
            IrType::Heap(IrHeapKind::Array),
            ints.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let array = b
                .emit(
                    Op::ArrayNew,
                    Vec::new(),
                    Some(Immediate::Capacity(4)),
                    IrType::Heap(IrHeapKind::Array),
                    ints.clone(),
                    Ownership::Owned,
                )
                .unwrap();
            b.emit_store_local(slot, array);
            for value in [10_i64, 20] {
                let a = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), ints.clone());
                let v = b.emit_const_i64(value);
                let _ = b.emit(
                    Op::ArrayPush,
                    vec![a, v],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            let isset_of = |b: &mut Builder<'_>, index: i64| {
                let a = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Array), ints.clone());
                let i = b.emit_const_i64(index);
                b.emit(
                    Op::ArrayIsset,
                    vec![a, i],
                    None,
                    IrType::I64,
                    PhpType::Bool,
                    Ownership::NonHeap,
                )
                .unwrap()
            };
            // Weighted digits rather than a sum, so a wrong total names WHICH probe was wrong.
            let present = isset_of(&mut b, 1);
            let past_end = isset_of(&mut b, 2);
            let negative = isset_of(&mut b, -1);

            let hundred = b.emit_const_i64(100);
            let ten = b.emit_const_i64(10);
            let a = b.emit(Op::IMul, vec![present, hundred], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let c = b.emit(Op::IMul, vec![past_end, ten], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let sum = b.emit(Op::IAdd, vec![a, c], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            let total = b.emit(Op::IAdd, vec![sum, negative], None, IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
            b.terminate(Terminator::Return { value: Some(total) });
        }
        module.add_function(f);
        if let Some(o) = invoke(&module, "fn_a", &[]) {
            assert_eq!(o, "100", "in range is set; past the end and negative are not");
        }
    }

    /// `$h = ["a"=>10, "b"=>20, "c"=>30]; unset($h["b"]); foreach ($h as $v) echo $v;` -> "1030"
    /// through `Op::HashUnset`. The removed entry is spliced out of the insertion-order chain,
    /// so the post-unset foreach walks only "a" and "c" in order, proving the linked-list
    /// unlink is correct through compiled iteration.
    #[test]
    fn hash_unset_then_foreach_skips_removed() {
        let assoc = PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        };
        let mut module = Module::new(Target::wasm());
        let keys: Vec<_> = ["a", "b", "c"].iter().map(|s| module.data.intern_string(s)).collect();
        let bkey = module.data.intern_string("b");
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        let slot = f.add_local(
            Some("h".to_string()),
            IrType::Heap(IrHeapKind::Hash),
            assoc.clone(),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let hash = b
                .emit(Op::HashNew, Vec::new(), Some(Immediate::Capacity(8)), IrType::Heap(IrHeapKind::Hash), assoc.clone(), Ownership::Owned)
                .unwrap();
            b.emit_store_local(slot, hash);
            for (i, &k) in keys.iter().enumerate() {
                let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
                let key = b.emit_const_str(k);
                let val = b.emit_const_i64(((i as i64) + 1) * 10);
                let _ = b.emit(Op::HashSet, vec![h, key, val], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            let key = b.emit_const_str(bkey);
            let _ = b.emit(Op::HashUnset, vec![h, key], None, IrType::Void, PhpType::Void, Ownership::NonHeap);
            let h = b.emit_load_local(slot, IrType::Heap(IrHeapKind::Hash), assoc.clone());
            emit_hash_foreach_loop(&mut b, h, Op::IterCurrentValue);
        }
        module.add_function(f);
        if let Some(o) = run_main(&module) {
            assert_eq!(o, "1030");
        }
    }

    // ----- P6a: object allocation + scalar properties + kind-4 decref -----

    /// Builds a `ClassInfo` with only the P6a-relevant fields populated
    /// (`class_id`, `properties`, `property_offsets`, `defaults`,
    /// `allow_dynamic_properties`) and every other field empty, mirroring a
    /// freshly-declared scalar-property class. Property offsets are assigned
    /// parent-first as `8 + i*16`, matching the object payload layout the lowering
    /// emits and reads.
    fn test_class_info(
        class_id: u64,
        properties: Vec<(String, PhpType)>,
        defaults: Vec<Option<Expr>>,
        allow_dynamic_properties: bool,
    ) -> ClassInfo {
        let property_offsets = properties
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), 8 + i * 16))
            .collect::<HashMap<_, _>>();
        ClassInfo {
            class_id,
            declaration_span: Span::dummy(),
            parent: None,
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            allow_dynamic_properties,
            constants: HashMap::new(),
            constant_types: HashMap::new(),
            constant_visibilities: HashMap::new(),
            constant_deprecations: HashMap::new(),
            final_constants: HashSet::new(),
            attribute_names: Vec::new(),
            attribute_args: Vec::new(),
            method_attribute_names: HashMap::new(),
            method_attribute_args: HashMap::new(),
            property_attribute_names: HashMap::new(),
            property_attribute_args: HashMap::new(),
            constant_attribute_names: HashMap::new(),
            constant_attribute_args: HashMap::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
            properties,
            property_offsets,
            property_declaring_classes: HashMap::new(),
            defaults,
            deferred_property_default_error: None,
            declared_interfaces: Vec::new(),
            property_visibilities: HashMap::new(),
            property_set_visibilities: HashMap::new(),
            declared_properties: HashSet::new(),
            property_declared_slots: Vec::new(),
            final_properties: HashSet::new(),
            readonly_properties: HashSet::new(),
            reference_properties: HashSet::new(),
            owned_reference_properties: HashSet::new(),
            promoted_properties: HashSet::new(),
            property_reference_slots: Vec::new(),
            abstract_properties: HashSet::new(),
            abstract_property_hooks: HashMap::new(),
            static_properties: Vec::new(),
            static_defaults: Vec::new(),
            static_property_declaring_classes: HashMap::new(),
            static_property_visibilities: HashMap::new(),
            declared_static_properties: HashSet::new(),
            final_static_properties: HashSet::new(),
            method_decls: Vec::new(),
            methods: HashMap::new(),
            static_methods: HashMap::new(),
            late_static_method_returns: HashMap::new(),
            late_static_static_method_returns: HashMap::new(),
            callable_method_return_sigs: HashMap::new(),
            callable_array_method_return_sigs: HashMap::new(),
            method_visibilities: HashMap::new(),
            final_methods: HashSet::new(),
            method_declaring_classes: HashMap::new(),
            method_impl_classes: HashMap::new(),
            vtable_methods: Vec::new(),
            vtable_slots: HashMap::new(),
            static_method_visibilities: HashMap::new(),
            final_static_methods: HashSet::new(),
            static_method_declaring_classes: HashMap::new(),
            static_method_impl_classes: HashMap::new(),
            static_vtable_methods: Vec::new(),
            static_vtable_slots: HashMap::new(),
            interfaces: Vec::new(),
            constructor_param_to_prop: Vec::new(),
            is_internal: false,
            eval_property_storage: false,
            clone_override_property_storage: false,
            scope_dynamic_property_storage: false,
            constant_order: Vec::new(),
            property_hooks: HashMap::new(),
            abstract_methods: HashSet::new(),
            abstract_static_methods: HashSet::new(),
            php_name: None,
            owns_php_name: false,
            property_initialization_order: Vec::new(),
            trait_collision_defaults: Vec::new(),
            owned_reference_property_slots: Default::default(),
            narrowed_vtable_slots: Default::default(),
        }
    }

    /// Builds a module with one declared class and one `fn_obj` function (no params,
    /// returns i64) whose body is `body`. The class is registered in
    /// `module.class_infos` and its name interned into `module.data.class_names`;
    /// each property name is interned into `module.data.strings` in declaration
    /// order. `body` receives the builder, the class data id, and the per-property
    /// string data ids (declaration order) and returns the i64 result. Run with
    /// `invoke(&module, "fn_obj", &[])`.
    fn object_fn_module(
        class_name: &str,
        properties: Vec<(String, PhpType)>,
        defaults: Vec<Option<Expr>>,
        body: impl FnOnce(&mut Builder, DataId, &[DataId]) -> ValueId,
    ) -> Module {
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class_name);
        let prop_data: Vec<DataId> = properties
            .iter()
            .map(|(n, _)| module.data.intern_string(n))
            .collect();
        module
            .class_infos
            .insert(class_name.to_string(), test_class_info(1, properties, defaults, false));
        let mut f = Function::new("obj".to_string(), IrType::I64, PhpType::Int);
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let result = body(&mut b, class_data, &prop_data);
            b.terminate(Terminator::Return { value: Some(result) });
        }
        module.add_function(f);
        module
    }

    /// Like `object_fn_module` but builds a `main` function (void, command mode) whose
    /// body is `body` (it performs its own `EchoValue`s and returns nothing). Run with
    /// `run_main(&module)`.
    fn object_main_module(
        class_name: &str,
        properties: Vec<(String, PhpType)>,
        defaults: Vec<Option<Expr>>,
        body: impl FnOnce(&mut Builder, DataId, &[DataId]),
    ) -> Module {
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class_name);
        let prop_data: Vec<DataId> = properties
            .iter()
            .map(|(n, _)| module.data.intern_string(n))
            .collect();
        module
            .class_infos
            .insert(class_name.to_string(), test_class_info(1, properties, defaults, false));
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            body(&mut b, class_data, &prop_data);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        module
    }

    /// Emits `new ClassName()` and returns the object value id (kind-4 heap block).
    fn emit_object_new(b: &mut Builder, class_name: &str, class_data: DataId) -> ValueId {
        b.emit(
            Op::ObjectNew,
            Vec::new(),
            Some(Immediate::Data(class_data)),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class_name.to_string()),
            Ownership::Owned,
        )
        .expect("ObjectNew lowers")
    }

    /// Emits `new ClassName(args...)`: `Op::ObjectNew` carrying the ctor USER args as
    /// operands (the receiver `$this` is NOT included — the backend prepends it).
    fn emit_object_new_with_args(
        b: &mut Builder,
        class_name: &str,
        class_data: DataId,
        args: Vec<ValueId>,
    ) -> ValueId {
        b.emit(
            Op::ObjectNew,
            args,
            Some(Immediate::Data(class_data)),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class_name.to_string()),
            Ownership::Owned,
        )
        .expect("ObjectNew with ctor args lowers")
    }

    /// Emits `$obj->$prop = $value` (PropSet is void).
    fn emit_prop_set(b: &mut Builder, obj: ValueId, prop_data: DataId, value: ValueId) {
        let _ = b.emit(
            Op::PropSet,
            vec![obj, value],
            Some(Immediate::Data(prop_data)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
    }

    /// Emits `$obj->$prop` with result ownership matching the runtime storage contract.
    fn emit_prop_get(
        b: &mut Builder,
        obj: ValueId,
        prop_data: DataId,
        ir: IrType,
        php: PhpType,
    ) -> ValueId {
        let ownership = if ir.is_refcounted_storage() {
            Ownership::Owned
        } else {
            Ownership::NonHeap
        };
        b.emit(
            Op::PropGet,
            vec![obj],
            Some(Immediate::Data(prop_data)),
            ir,
            php,
            ownership,
        )
        .expect("PropGet lowers")
    }

    /// Emits `echo $s` for an interned string literal: persists the literal to an owned
    /// heap copy (`Op::Acquire` -> `__rt_str_persist`) then `Op::EchoValue`s it. The
    /// owned copy is transient (not released here); for short dtor-marker strings the
    /// one-block leak is acceptable in a test harness.
    fn echo_str(b: &mut Builder, str_data: DataId) {
        let lit = b.emit_const_str(str_data);
        let owned = b
            .emit(Op::Acquire, vec![lit], None, IrType::Str, PhpType::Str, Ownership::Owned)
            .unwrap();
        let _ = b.emit(
            Op::EchoValue,
            vec![owned],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
    }

    /// `new P{int x; int y}; x=3; y=4; return x+y` -> "7". Verifies alloc + scalar
    /// PropSet/PropGet round-trip for two int properties at offsets 8 and 24.
    #[test]
    fn object_new_scalar_props_roundtrip() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int), ("y".to_string(), PhpType::Int)],
            vec![None, None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let v0 = b.emit_const_i64(3);
                emit_prop_set(b, obj, pd[0], v0);
                let v1 = b.emit_const_i64(4);
                emit_prop_set(b, obj, pd[1], v1);
                let x = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int);
                let y = emit_prop_get(b, obj, pd[1], IrType::I64, PhpType::Int);
                b.emit(Op::IAdd, vec![x, y], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                    .unwrap()
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "7");
        }
    }

    /// `new P{int x = 5}; return x` -> "5". Verifies the int property default is
    /// emitted by `ObjectNew` (read straight back, no PropSet).
    #[test]
    fn object_int_default_is_emitted() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int)],
            vec![Some(Expr { kind: ExprKind::IntLiteral(5), span: Span::dummy() })],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int)
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "5");
        }
    }

    /// `new P{int x}; return x` -> "0". Verifies an unset (no-default) int property
    /// reads as zero: the `ObjectNew` zeroing loop wrote `(0, 0)` and no default follows.
    #[test]
    fn object_unset_int_property_reads_zero() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int)
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "0");
        }
    }

    /// `new P{int x}; x=1; x=2; return x` -> "2". Verifies PropSet overwrites the
    /// previous scalar value in place (same slot, last write wins).
    #[test]
    fn object_prop_set_overwrites() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let one = b.emit_const_i64(1);
                emit_prop_set(b, obj, pd[0], one);
                let two = b.emit_const_i64(2);
                emit_prop_set(b, obj, pd[0], two);
                emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int)
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "2");
        }
    }

    /// Two instances of `P{int x}` with `a.x=1`, `b.x=2` -> `a.x*10 + b.x` = "12".
    /// Verifies distinct `ObjectNew` allocations do not share property storage.
    #[test]
    fn object_two_instances_are_independent() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int)],
            vec![None],
            |b, cd, pd| {
                let a = emit_object_new(b, class, cd);
                let bb = emit_object_new(b, class, cd);
                let one = b.emit_const_i64(1);
                emit_prop_set(b, a, pd[0], one);
                let two = b.emit_const_i64(2);
                emit_prop_set(b, bb, pd[0], two);
                let av = emit_prop_get(b, a, pd[0], IrType::I64, PhpType::Int);
                let bv = emit_prop_get(b, bb, pd[0], IrType::I64, PhpType::Int);
                let ten = b.emit_const_i64(10);
                let scaled = b.emit(
                    Op::IMul,
                    vec![av, ten],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
                b.emit(Op::IAdd, vec![scaled, bv], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                    .unwrap()
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "12");
        }
    }

    /// `new Q{int x; int y}` (Q inherits P{x}) with the flattened parent-first
    /// property list `[(x,Int),(y,Int)]`; `x=1; y=2; return x+y` -> "3". Verifies the
    /// parent-first offset layout (`x` at offset 8, `y` at offset 24) the lowering
    /// reads from `ClassInfo.property_offsets`.
    #[test]
    fn object_inherited_property_offsets() {
        let class = "Q";
        let m = object_fn_module(
            class,
            vec![("x".to_string(), PhpType::Int), ("y".to_string(), PhpType::Int)],
            vec![None, None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let one = b.emit_const_i64(1);
                emit_prop_set(b, obj, pd[0], one);
                let two = b.emit_const_i64(2);
                emit_prop_set(b, obj, pd[1], two);
                let x = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int);
                let y = emit_prop_get(b, obj, pd[1], IrType::I64, PhpType::Int);
                b.emit(Op::IAdd, vec![x, y], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                    .unwrap()
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "3");
        }
    }

    /// `new P{int a; int b; int c}; a=1; b=2; c=3; return c*100+b*10+a` -> "321".
    /// Verifies the non-zero-index offset math `8 + i*16` for i = 0, 1, 2 (slots at
    /// 8, 24, 40) so a later property does not clobber an earlier one.
    #[test]
    fn object_multi_property_nonzero_index_offsets() {
        let class = "P";
        let m = object_fn_module(
            class,
            vec![
                ("a".to_string(), PhpType::Int),
                ("b".to_string(), PhpType::Int),
                ("c".to_string(), PhpType::Int),
            ],
            vec![None, None, None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let one = b.emit_const_i64(1);
                emit_prop_set(b, obj, pd[0], one);
                let two = b.emit_const_i64(2);
                emit_prop_set(b, obj, pd[1], two);
                let three = b.emit_const_i64(3);
                emit_prop_set(b, obj, pd[2], three);
                let a = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int);
                let bb = emit_prop_get(b, obj, pd[1], IrType::I64, PhpType::Int);
                let c = emit_prop_get(b, obj, pd[2], IrType::I64, PhpType::Int);
                let hundred = b.emit_const_i64(100);
                let c100 = b.emit(
                    Op::IMul,
                    vec![c, hundred],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
                let ten = b.emit_const_i64(10);
                let b10 = b.emit(
                    Op::IMul,
                    vec![bb, ten],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
                let sum = b.emit(
                    Op::IAdd,
                    vec![c100, b10],
                    None,
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                )
                .unwrap();
                b.emit(Op::IAdd, vec![sum, a], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
                    .unwrap()
            },
        );
        if let Some(o) = invoke(&m, "fn_obj", &[]) {
            assert_eq!(o, "321");
        }
    }

    /// `echo $p->x` for `new P{int x}; x=42` -> "42". Verifies the int property load
    /// feeds `EchoValue` (int -> decimal stdout) through `run_main`.
    #[test]
    fn object_echo_int_property() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("x".to_string(), PhpType::Int)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let v = b.emit_const_i64(42);
                emit_prop_set(b, obj, pd[0], v);
                let x = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Int);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![x],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "42");
        }
    }

    /// `echo $p->f` for `new P{float f = 2.5}` -> "2.5". Verifies the float property
    /// default is emitted as raw f64 bits and read back by `f64.load`, then echoed.
    #[test]
    fn object_float_default_echo() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("f".to_string(), PhpType::Float)],
            vec![Some(Expr { kind: ExprKind::FloatLiteral(2.5), span: Span::dummy() })],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let f = emit_prop_get(b, obj, pd[0], IrType::F64, PhpType::Float);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![f],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "2.5");
        }
    }

    /// `echo $p->f` for `new P{float f}; f=3.5` -> "3.5". Verifies a PropSet float
    /// stores via `f64.store` and reads back via `f64.load` then echoes.
    #[test]
    fn object_float_prop_set_then_echo() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("f".to_string(), PhpType::Float)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let v = b.emit_const_f64(3.5);
                emit_prop_set(b, obj, pd[0], v);
                let f = emit_prop_get(b, obj, pd[0], IrType::F64, PhpType::Float);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![f],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "3.5");
        }
    }

    /// `echo $p->b` for `new P{bool b = true}` -> "1". Verifies the bool property
    /// default is emitted as i64 1 and echoed (true -> "1").
    #[test]
    fn object_bool_default_echo() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("b".to_string(), PhpType::Bool)],
            vec![Some(Expr { kind: ExprKind::BoolLiteral(true), span: Span::dummy() })],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let bv = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Bool);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![bv],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "1");
        }
    }

    /// `echo $p->b` for `new P{bool b}; b=false` -> "" (false echoes as empty). Verifies
    /// a PropSet bool stores 0 and echoes as nothing (matching the `echo_booleans` test).
    #[test]
    fn object_bool_prop_set_false_echo_empty() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("b".to_string(), PhpType::Bool)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let v = b.emit_const_bool(false);
                emit_prop_set(b, obj, pd[0], v);
                let bv = emit_prop_get(b, obj, pd[0], IrType::I64, PhpType::Bool);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![bv],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "");
        }
    }

    /// `new P{mixed m}; $o->m = 42; echo $o->m` -> "42". Verifies the P6b Mixed-property
    /// BOX path: PropSet of a scalar into a mixed slot boxes it via `__rt_mixed_from_value`
    /// (tag 0 / int) after releasing the previous (zero) slot value, and PropGet returns an
    /// owned mixed cell whose `EchoValue` dispatches by runtime tag to `__rt_itoa`.
    #[test]
    fn object_mixed_prop_box_int_then_echo() {
        let class = "P";
        let m = object_main_module(
            class,
            vec![("m".to_string(), PhpType::Mixed)],
            vec![None],
            |b, cd, pd| {
                let obj = emit_object_new(b, class, cd);
                let v = b.emit_const_i64(42);
                emit_prop_set(b, obj, pd[0], v);
                let mv = emit_prop_get(b, obj, pd[0], IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![mv],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            },
        );
        if let Some(o) = run_main(&m) {
            assert_eq!(o, "42");
        }
    }

    /// `new P{string s}; $o->s = "hi"; echo $o->s` -> "hi". Verifies the P6b string-property
    /// path: PropSet persists a copy into the slot (lo = ptr, hi = len) after releasing the
    /// previous (zero) value, and PropGet persists the read copy so `EchoValue` writes the
    /// exact bytes via `__rt_echo_str`. Built inline (not via `object_main_module`) so the
    /// string literal can be interned and its `DataId` moved into the body.
    #[test]
    fn object_string_prop_set_then_echo() {
        let class = "P";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("s");
        let hi = module.data.intern_string("hi");
        module.class_infos.insert(
            class.to_string(),
            test_class_info(1, vec![("s".to_string(), PhpType::Str)], vec![None], false),
        );
        let mut f = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        f.flags.is_main = true;
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let s = b.emit_const_str(hi);
            emit_prop_set(&mut b, obj, prop_data, s);
            let sv = emit_prop_get(&mut b, obj, prop_data, IrType::Str, PhpType::Str);
            let _ = b.emit(
                Op::EchoValue,
                vec![sv],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(f);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    // ----- P6c: __construct + $this param convention -----

    /// Builds a `FunctionSig` over the given user params (no defaults, no by-ref,
    /// no variadic) with the given return type. `$this` / `__elephc_called_class_id`
    /// are backend conventions (hidden leading param), not declared params, so
    /// `sig.params` lists only the user params — matching the native signatures.
    fn method_sig(user_params: &[(&str, PhpType)], return_type: PhpType) -> FunctionSig {
        FunctionSig {
            params: user_params
                .iter()
                .map(|(n, t)| (n.to_string(), t.clone()))
                .collect(),
            param_type_exprs: (0..user_params.len()).map(|_| None).collect(),
            param_attributes: (0..user_params.len()).map(|_| Vec::new()).collect(),
            defaults: (0..user_params.len()).map(|_| None).collect(),
            return_type,
            declared_return: true,
            ref_params: (0..user_params.len()).map(|_| false).collect(),
            declared_params: (0..user_params.len()).map(|_| true).collect(),
            variadic: None,
            deprecation: None,
            is_generator: false,
            by_ref_return: false,
        }
    }

    /// Builds a `__construct` `FunctionSig` over the given user params (no defaults,
    /// no by-ref, no variadic). `$this` is NOT included: it is a backend convention
    /// (hidden leading param), not a declared param, so `sig.params` lists only the
    /// user params — matching the native `__construct` signature.
    fn ctor_sig(user_params: &[(&str, PhpType)]) -> FunctionSig {
        method_sig(user_params, PhpType::Void)
    }

    /// `new P(42)` where `P::__construct(int $v){ $this->x = $v; }` -> echo `$o->x` = "42".
    /// Verifies the full P6c path: `Op::ObjectNew` carries the ctor user arg, the backend
    /// resolves `__construct`, prepends the fresh object as `$this`, calls `P::__construct`
    /// with `[this, 42]`, and the ctor body's `PropSet` writes the arg into property `x`.
    #[test]
    fn object_ctor_one_arg_sets_prop_then_echo() {
        let class = "P";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("x");
        // Class P: one int property x (no default) + a declared __construct(int $v).
        let mut ci = test_class_info(1, vec![("x".to_string(), PhpType::Int)], vec![None], false);
        let ctor_key = crate::names::php_symbol_key("__construct");
        ci.methods.insert(ctor_key.clone(), ctor_sig(&[("v", PhpType::Int)]));
        ci.method_impl_classes.insert(ctor_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        // P::__construct(this, int $v): $this->x = $v. Params are [this, v]; slots map
        // 0->this (param 0), 1->v (param 1) in lower_function's param<->local mapping.
        let mut ctor = Function::new(format!("{}::__construct", class), IrType::Void, PhpType::Void);
        ctor.flags.is_method = true;
        ctor.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Object),
            php_type: PhpType::Object(class.to_string()),
            by_ref: false,
            variadic: false,
        });
        ctor.params.push(FunctionParam {
            name: "v".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let this_slot = ctor.add_local(
            Some("this".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        let v_slot = ctor.add_local(
            Some("v".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut ctor);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // Materialize $this and $v as ValueIds before the PropSet.
            let this = b.emit_load_local(
                this_slot,
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let v = b.emit_load_local(v_slot, IrType::I64, PhpType::Int);
            emit_prop_set(&mut b, this, prop_data, v);
            b.terminate(Terminator::Return { value: None });
        }
        module.class_methods.push(ctor);

        // main: $o = new P(42); echo $o->x;
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arg = b.emit_const_i64(42);
            let obj = emit_object_new_with_args(&mut b, class, class_data, vec![arg]);
            let x = emit_prop_get(&mut b, obj, prop_data, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![x],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "42");
        }
    }

    /// `new P()` where `P::__construct(){ $this->x = 7; }` (property default 0) -> echo = "7".
    /// Verifies a 0-arg ctor is STILL called (operands empty but ctor present): `$this` is
    /// passed alone, so the ctor body overwrites the default-0 property with 7. Proves the
    /// "ctor present -> call regardless of operand count" gate path.
    #[test]
    fn object_ctor_zero_arg_sets_default_prop_then_echo() {
        let class = "P";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("x");
        // Property x with a scalar default 0 (written before the ctor), then ctor sets 7.
        let default_zero = Expr { kind: ExprKind::IntLiteral(0), span: Span::dummy() };
        let mut ci = test_class_info(
            1,
            vec![("x".to_string(), PhpType::Int)],
            vec![Some(default_zero)],
            false,
        );
        let ctor_key = crate::names::php_symbol_key("__construct");
        ci.methods.insert(ctor_key.clone(), ctor_sig(&[]));
        ci.method_impl_classes.insert(ctor_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        // P::__construct(this): $this->x = 7. One param (this), one slot.
        let mut ctor = Function::new(format!("{}::__construct", class), IrType::Void, PhpType::Void);
        ctor.flags.is_method = true;
        ctor.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Object),
            php_type: PhpType::Object(class.to_string()),
            by_ref: false,
            variadic: false,
        });
        let this_slot = ctor.add_local(
            Some("this".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut ctor);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let this = b.emit_load_local(
                this_slot,
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let seven = b.emit_const_i64(7);
            emit_prop_set(&mut b, this, prop_data, seven);
            b.terminate(Terminator::Return { value: None });
        }
        module.class_methods.push(ctor);

        // main: $o = new P(); echo $o->x; (ObjectNew with no operands -> 0-arg ctor call)
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let x = emit_prop_get(&mut b, obj, prop_data, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![x],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// `new P(1)` on a class with NO `__construct` must fail lowering (gate: no ctor +
    /// operands -> Unsupported). Confirms the backend rejects args-without-ctor instead of
    /// silently dropping them, mirroring the native `lower_new_object` gate.
    #[test]
    fn object_no_ctor_args_rejected() {
        let class = "P";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("x");
        module.class_infos.insert(
            class.to_string(),
            test_class_info(1, vec![("x".to_string(), PhpType::Int)], vec![None], false),
        );
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arg = b.emit_const_i64(1);
            // ObjectNew with 1 arg but no __construct -> generate() must return Err.
            let _ = emit_object_new_with_args(&mut b, class, class_data, vec![arg]);
            // An echo so the block is reachable and well-formed even though we expect a
            // lowering error before this point.
            let x = emit_prop_get(&mut b, arg, prop_data, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![x],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let err = generate(&module, Emit::Executable).expect_err("lowering should reject ctor args without __construct");
        assert!(
            err.to_string().contains("no __construct"),
            "unexpected error message: {err}"
        );
    }

    // ----- P6d: vtable dispatch + MethodCall/StaticMethodCall -----

    /// Builds an instance method `Function` named `{class}::{method}` with the given
    /// result type and `$this` as hidden param 0 (slot 0). The body closure receives
    /// the builder and the `$this` value id, and returns the method result (or `None`
    /// for a void method). Mirrors the P6c `__construct` builder pattern.
    fn instance_method_fn(
        class: &str,
        method: &str,
        ret_ir: IrType,
        ret_php: PhpType,
        body: impl FnOnce(&mut Builder, ValueId) -> Option<ValueId>,
    ) -> Function {
        let mut f = Function::new(format!("{}::{}", class, method), ret_ir, ret_php);
        f.flags.is_method = true;
        f.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Object),
            php_type: PhpType::Object(class.to_string()),
            by_ref: false,
            variadic: false,
        });
        let this_slot = f.add_local(
            Some("this".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let this = b.emit_load_local(
                this_slot,
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let ret = body(&mut b, this);
            b.terminate(Terminator::Return { value: ret });
        }
        f
    }

    /// Builds an instance method `Function` named `{class}::{method}` with `this` plus
    /// `user_params` as parameters, returning the body's result. The body closure
    /// receives the builder and the loaded values in order `[this, arg0, arg1, ...]`.
    /// Used by P6f tests that need a method with user arguments (the plain
    /// `instance_method_fn` only models `this`).
    fn instance_method_fn_with_args(
        class: &str,
        method: &str,
        user_params: &[(&str, IrType, PhpType)],
        ret_ir: IrType,
        ret_php: PhpType,
        body: impl FnOnce(&mut Builder, &[ValueId]) -> Option<ValueId>,
    ) -> Function {
        let mut f = Function::new(format!("{}::{}", class, method), ret_ir, ret_php);
        f.flags.is_method = true;
        f.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Object),
            php_type: PhpType::Object(class.to_string()),
            by_ref: false,
            variadic: false,
        });
        let this_slot = f.add_local(
            Some("this".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        let mut arg_slots: Vec<(LocalSlotId, IrType, PhpType)> = Vec::new();
        for (pname, ir, php) in user_params {
            f.params.push(FunctionParam {
                name: pname.to_string(),
                ir_type: *ir,
                php_type: php.clone(),
                by_ref: false,
                variadic: false,
            });
            let slot = f.add_local(Some(pname.to_string()), *ir, php.clone(), LocalKind::PhpLocal);
            arg_slots.push((slot, *ir, php.clone()));
        }
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let this = b.emit_load_local(
                this_slot,
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let mut loaded = vec![this];
            for (slot, ir, php) in &arg_slots {
                loaded.push(b.emit_load_local(*slot, *ir, php.clone()));
            }
            let ret = body(&mut b, &loaded);
            b.terminate(Terminator::Return { value: ret });
        }
        f
    }

    /// Builds a static method `Function` named `{class}::{method}` with the given result
    /// type and `__elephc_called_class_id` (i64) as hidden param 0 (slot 0). The body
    /// closure receives the builder and the loaded `called_class_id` value id.
    fn static_method_fn(
        class: &str,
        method: &str,
        ret_ir: IrType,
        ret_php: PhpType,
        body: impl FnOnce(&mut Builder, ValueId) -> Option<ValueId>,
    ) -> Function {
        let mut f = Function::new(format!("{}::{}", class, method), ret_ir, ret_php);
        f.flags.is_method = true;
        f.flags.is_static = true;
        f.params.push(FunctionParam {
            name: "__elephc_called_class_id".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let cid_slot = f.add_local(
            Some("__elephc_called_class_id".to_string()),
            IrType::I64,
            PhpType::Int,
            LocalKind::PhpLocal,
        );
        {
            let mut b = Builder::new(&mut f);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let cid = b.emit_load_local(cid_slot, IrType::I64, PhpType::Int);
            let ret = body(&mut b, cid);
            b.terminate(Terminator::Return { value: ret });
        }
        f
    }

    /// Builds a string-returning free function that makes its literal address observable in WAT.
    fn string_returning_function(name: &str, literal: DataId) -> Function {
        let mut function = Function::new(name.to_string(), IrType::Str, PhpType::Str);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_str(literal);
            builder.terminate(Terminator::Return { value: Some(value) });
        }
        function
    }

    /// Builds a one-capture closure whose tag table participates in static-data allocation.
    fn captured_void_closure(name: &str, ir_type: IrType, php_type: PhpType) -> Function {
        let mut function = Function::new(name.to_string(), IrType::Void, PhpType::Void);
        function.flags.is_closure = true;
        function.flags.closure_capture_count = 1;
        function.params.push(FunctionParam {
            name: "capture".to_string(),
            ir_type,
            php_type: php_type.clone(),
            by_ref: false,
            variadic: false,
        });
        function.add_local(
            Some("capture".to_string()),
            ir_type,
            php_type,
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        function
    }

    /// Builds the same semantic module with every backend-relevant insertion order reversed.
    fn determinism_module(reverse: bool) -> Module {
        let mut module = Module::new(Target::wasm());

        let (alpha_literal, zeta_literal) = if reverse {
            let alpha = module.data.intern_string("alpha");
            let zeta = module.data.intern_string("zeta");
            (alpha, zeta)
        } else {
            let zeta = module.data.intern_string("zeta");
            let alpha = module.data.intern_string("alpha");
            (alpha, zeta)
        };
        let alpha_function = string_returning_function("read_alpha", alpha_literal);
        let zeta_function = string_returning_function("read_zeta", zeta_literal);
        if reverse {
            module.add_function(zeta_function);
            module.add_function(alpha_function);
        } else {
            module.add_function(alpha_function);
            module.add_function(zeta_function);
        }

        let alpha_closure = captured_void_closure(
            "__eir_closure_alpha_0",
            IrType::Str,
            PhpType::Str,
        );
        let zeta_closure =
            captured_void_closure("__eir_closure_zeta_0", IrType::I64, PhpType::Int);
        if reverse {
            module.add_closure(zeta_closure);
            module.add_closure(alpha_closure);
        } else {
            module.add_closure(alpha_closure);
            module.add_closure(zeta_closure);
        }

        let method_order = if reverse {
            ["beta", "alpha"]
        } else {
            ["alpha", "beta"]
        };
        let mut alpha_class =
            test_class_info(7, vec![("name".to_string(), PhpType::Str)], vec![None], false);
        let mut zeta_class =
            test_class_info(2, vec![("value".to_string(), PhpType::Int)], vec![None], false);
        for method in method_order {
            let method_key = crate::names::php_symbol_key(method);
            alpha_class
                .methods
                .insert(method_key.clone(), method_sig(&[], PhpType::Int));
            alpha_class
                .method_impl_classes
                .insert(method_key.clone(), "AlphaClass".to_string());
            alpha_class
                .vtable_slots
                .insert(method_key.clone(), alpha_class.vtable_slots.len());
            zeta_class
                .methods
                .insert(method_key.clone(), method_sig(&[], PhpType::Int));
            zeta_class
                .method_impl_classes
                .insert(method_key.clone(), "ZetaClass".to_string());
            zeta_class
                .vtable_slots
                .insert(method_key, zeta_class.vtable_slots.len());
        }
        alpha_class.vtable_methods = vec!["alpha".to_string(), "beta".to_string()];
        zeta_class.vtable_methods = vec!["alpha".to_string(), "beta".to_string()];
        if reverse {
            module
                .class_infos
                .insert("ZetaClass".to_string(), zeta_class);
            module
                .class_infos
                .insert("AlphaClass".to_string(), alpha_class);
        } else {
            module
                .class_infos
                .insert("AlphaClass".to_string(), alpha_class);
            module
                .class_infos
                .insert("ZetaClass".to_string(), zeta_class);
        }

        let mut class_methods = Vec::new();
        for (class, value) in [("AlphaClass", 10), ("ZetaClass", 20)] {
            for (method, delta) in [("alpha", 1), ("beta", 2)] {
                class_methods.push(instance_method_fn(
                    class,
                    method,
                    IrType::I64,
                    PhpType::Int,
                    move |builder, _| Some(builder.emit_const_i64(value + delta)),
                ));
            }
        }
        if reverse {
            class_methods.reverse();
        }
        module.class_methods = class_methods;
        module
    }

    /// Verifies stable interning, metadata addresses, synthetic IDs, and WAT ordering.
    #[test]
    fn wasm_generation_is_independent_of_insertion_order() {
        let forward = generate(&determinism_module(false), Emit::Executable)
            .expect("forward insertion order should lower");
        let reverse = generate(&determinism_module(true), Emit::Executable)
            .expect("reverse insertion order should lower");

        assert_eq!(forward, reverse);
        assemble_and_validate(&forward);
    }

    /// Emits `$obj->method(args...)` (Op::MethodCall): operands are `[receiver, args...]`,
    /// the immediate is the interned method-name string. Returns the result value id.
    fn emit_method_call(
        b: &mut Builder,
        receiver: ValueId,
        method_data: DataId,
        args: Vec<ValueId>,
        result_ir: IrType,
        result_php: PhpType,
    ) -> ValueId {
        let mut operands = vec![receiver];
        operands.extend(args);
        b.emit(
            Op::MethodCall,
            operands,
            Some(Immediate::Data(method_data)),
            result_ir,
            result_php,
            Ownership::Owned,
        )
        .expect("MethodCall lowers")
    }

    /// Emits `Receiver::method(args...)` (Op::StaticMethodCall): operands are the user
    /// args only, the immediate is the interned `"Receiver::method"` string. Returns
    /// the result value id.
    fn emit_static_method_call(
        b: &mut Builder,
        target_data: DataId,
        args: Vec<ValueId>,
        result_ir: IrType,
        result_php: PhpType,
    ) -> ValueId {
        b.emit(
            Op::StaticMethodCall,
            args,
            Some(Immediate::Data(target_data)),
            result_ir,
            result_php,
            Ownership::Owned,
        )
        .expect("StaticMethodCall lowers")
    }

    /// `new PdD1()->get()` where `get` is final -> direct call returns 7.
    /// Verifies the direct (non-dispatched) MethodCall path: a final method occupies a
    /// vtable slot but takes the direct call, and no dispatch stub is emitted for it.
    #[test]
    fn method_direct_call_returns_value() {
        let class = "PdD1";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        ci.method_impl_classes.insert(get_key.clone(), class.to_string());
        // `get` is final: it carries a vtable slot but takes the direct path (no dispatch).
        ci.vtable_slots.insert(get_key.clone(), 0);
        ci.final_methods.insert(get_key);
        module.class_infos.insert(class.to_string(), ci);

        module.class_methods.push(instance_method_fn(
            class,
            "get",
            IrType::I64,
            PhpType::Int,
            |b, _this| Some(b.emit_const_i64(7)),
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_method_call(&mut b, obj, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// `PdD2::sm()` named static call returns 99. Verifies the true-static path: a
    /// constant `called_class_id` (i64 hidden param 0) is pushed before the user args.
    #[test]
    fn static_method_named_direct_call() {
        let class = "PdD2";
        let mut module = Module::new(Target::wasm());
        let target_data = module.data.intern_string("PdD2::sm");
        let sm_key = crate::names::php_symbol_key("sm");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.static_methods
            .insert(sm_key.clone(), method_sig(&[], PhpType::Int));
        ci.static_method_impl_classes
            .insert(sm_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        module.class_methods.push(static_method_fn(
            class,
            "sm",
            IrType::I64,
            PhpType::Int,
            |b, _cid| Some(b.emit_const_i64(99)),
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let r = emit_static_method_call(&mut b, target_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "99");
        }
    }

    /// `LsbA::start()` and `LsbB::start()` share ONE body — `return new static();` — and must
    /// build different classes. Both classes declare `$n` at the same offset with different
    /// defaults, so the printed `1122` is the only evidence that `Op::DynamicObjectNew`
    /// dispatched on the called-class id its caller forwarded rather than on the defining class.
    /// A backend that resolved `static` to the method's own class would print `1111`.
    #[test]
    fn new_static_dispatches_on_the_called_class() {
        let base = "LsbA";
        let derived = "LsbB";
        let mut module = Module::new(Target::wasm());
        let late_bound = module.data.intern_class_name("static");
        let constraint = module.data.intern_class_name(&format!("{base}|{base}"));
        let base_target = module.data.intern_string(&format!("{base}::start"));
        let derived_target = module.data.intern_string(&format!("{derived}::start"));
        let n_data = module.data.intern_string("n");

        let start_key = crate::names::php_symbol_key("start");
        let int_default = |value: i64| {
            vec![Some(Expr {
                kind: ExprKind::IntLiteral(value),
                span: Span::dummy(),
            })]
        };
        let mut base_info = test_class_info(
            1,
            vec![("n".to_string(), PhpType::Int)],
            int_default(11),
            false,
        );
        base_info
            .static_methods
            .insert(start_key.clone(), method_sig(&[], PhpType::Object(base.to_string())));
        base_info
            .static_method_impl_classes
            .insert(start_key.clone(), base.to_string());
        module.class_infos.insert(base.to_string(), base_info);

        let mut derived_info = test_class_info(
            2,
            vec![("n".to_string(), PhpType::Int)],
            int_default(22),
            false,
        );
        derived_info.parent = Some(base.to_string());
        derived_info
            .static_methods
            .insert(start_key.clone(), method_sig(&[], PhpType::Object(base.to_string())));
        derived_info
            .static_method_impl_classes
            .insert(start_key, base.to_string());
        module.class_infos.insert(derived.to_string(), derived_info);

        module.class_methods.push(static_method_fn(
            base,
            "start",
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(base.to_string()),
            |b, _cid| {
                let name = b
                    .emit(
                        Op::ConstClassName,
                        vec![],
                        Some(Immediate::Data(late_bound)),
                        IrType::Str,
                        PhpType::Str,
                        Ownership::MaybeOwned,
                    )
                    .expect("ConstClassName lowers");
                Some(
                    b.emit(
                        Op::DynamicObjectNew,
                        vec![name],
                        Some(Immediate::Data(constraint)),
                        IrType::Heap(IrHeapKind::Object),
                        PhpType::Object(base.to_string()),
                        Ownership::Owned,
                    )
                    .expect("DynamicObjectNew lowers"),
                )
            },
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            for target in [base_target, derived_target] {
                let object = emit_static_method_call(
                    &mut b,
                    target,
                    vec![],
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object(base.to_string()),
                );
                let n = emit_prop_get(&mut b, object, n_data, IrType::I64, PhpType::Int);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![n],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "1122");
        }
    }

    /// `PdD3Base::get()` -> 100, `PdD3Der` overrides `get()` -> 999. Both receivers
    /// route to ONE introducer-scoped dispatch stub keyed by `class_id`; a Base object
    /// prints 100 and a Der object prints 999, proving the override dispatches correctly.
    #[test]
    fn method_vtable_dispatch_calls_override() {
        let base = "PdD3Base";
        let der = "PdD3Der";
        let mut module = Module::new(Target::wasm());
        let base_data = module.data.intern_class_name(base);
        let der_data = module.data.intern_class_name(der);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");

        // Base (id 1): introduces the virtual `get` slot (index 0); not final.
        let mut base_ci = test_class_info(1, vec![], vec![], false);
        base_ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        base_ci
            .method_impl_classes
            .insert(get_key.clone(), base.to_string());
        base_ci.vtable_slots.insert(get_key.clone(), 0);
        module.class_infos.insert(base.to_string(), base_ci);

        // Der (id 2): inherits the slot (same index 0), overrides `get`.
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        der_ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        der_ci
            .method_impl_classes
            .insert(get_key.clone(), der.to_string());
        der_ci.vtable_slots.insert(get_key.clone(), 0);
        module.class_infos.insert(der.to_string(), der_ci);

        module.class_methods.push(instance_method_fn(
            base,
            "get",
            IrType::I64,
            PhpType::Int,
            |b, _this| Some(b.emit_const_i64(100)),
        ));
        module.class_methods.push(instance_method_fn(
            der,
            "get",
            IrType::I64,
            PhpType::Int,
            |b, _this| Some(b.emit_const_i64(999)),
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let bo = emit_object_new(&mut b, base, base_data);
            let br = emit_method_call(&mut b, bo, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![br],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let d = emit_object_new(&mut b, der, der_data);
            let dr = emit_method_call(&mut b, d, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![dr],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "100999");
        }
    }

    /// `PdD4::caller()` returns `self::ig()` (55). Verifies the lexical instance
    /// fallback: `self::ig` resolves to the instance method `ig` and forwards the
    /// current `$this` (slot 0) as the receiver instead of pushing a `called_class_id`.
    #[test]
    fn static_self_lexical_instance_call() {
        let class = "PdD4";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let ig_data = module.data.intern_string("self::ig");
        let caller_data = module.data.intern_string("caller");
        let ig_key = crate::names::php_symbol_key("ig");
        let caller_key = crate::names::php_symbol_key("caller");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(ig_key.clone(), method_sig(&[], PhpType::Int));
        ci.method_impl_classes.insert(ig_key.clone(), class.to_string());
        ci.methods.insert(caller_key.clone(), method_sig(&[], PhpType::Int));
        ci.method_impl_classes
            .insert(caller_key.clone(), class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        module.class_methods.push(instance_method_fn(
            class,
            "ig",
            IrType::I64,
            PhpType::Int,
            |b, _this| Some(b.emit_const_i64(55)),
        ));
        module.class_methods.push(instance_method_fn(
            class,
            "caller",
            IrType::I64,
            PhpType::Int,
            |b, _this| Some(emit_static_method_call(b, ig_data, vec![], IrType::I64, PhpType::Int)),
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_method_call(&mut b, obj, caller_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "55");
        }
    }

    /// A method call on a `Mixed`-typed receiver with no candidate class in the closed
    /// world is admitted: the class-id ladder lowers only its fatal arms, which is exactly
    /// the `Error` php raises at run time for a receiver that has no such method. A mixed
    /// holding an int therefore compiles and fails only when run.
    #[test]
    fn method_on_mixed_receiver_lowers_fatal_ladder() {
        let mut module = Module::new(Target::wasm());
        let m_data = module.data.intern_string("m");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(7);
            let mixed = b
                .emit(
                    Op::MixedBox,
                    vec![n],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .expect("MixedBox lowers");
            let _ = b.emit(
                Op::MethodCall,
                vec![mixed],
                Some(Immediate::Data(m_data)),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let wat = generate(&module, Emit::Executable)
            .expect("method call on a mixed receiver with no candidate is admitted");
        assert!(
            wat.contains("__rt_fail") || wat.contains("proc_exit"),
            "the ladder's fatal arm must be present: {wat}"
        );
    }

    // ----- P6e: destructors __destruct + _class_destruct_ptrs -----

    /// Registers a class with a `__destruct` (impl = `class` itself) and pushes the
    /// matching `__destruct` instance method into `module.class_methods`. Mirrors what
    /// the checker populates (`methods` + `method_impl_classes`) for a self-declared
    /// destructor. Returns the lowered `__destruct` function name for reference.
    fn register_dtor_class(module: &mut Module, class: &str, class_id: u64, dtor_str: &str) {
        let dtor_data = module.data.intern_string(dtor_str);
        let destruct_key = crate::names::php_symbol_key("__destruct");
        let mut ci = test_class_info(class_id, vec![], vec![], false);
        ci.methods
            .insert(destruct_key.clone(), method_sig(&[], PhpType::Void));
        ci.method_impl_classes
            .insert(destruct_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        module.class_methods.push(instance_method_fn(
            class,
            "__destruct",
            IrType::Void,
            PhpType::Void,
            move |b, _this| {
                echo_str(b, dtor_data);
                None
            },
        ));
    }

    /// `new P6eA()` released at scope end runs `__destruct`, which echoes `"dtor"`.
    /// Verifies the P6e free path: `Op::Release` -> `__rt_decref_any` kind-4 ->
    /// `__rt_decref_object` -> mark-0 -> `__rt_call_object_destructor` -> the `P6eA` arm
    /// calls `fn_P6eA____destruct` -> echoes the marker.
    #[test]
    fn destructor_runs_on_last_release() {
        let mut module = Module::new(Target::wasm());
        let class = "P6eA";
        let before_data = module.data.intern_string("before");
        register_dtor_class(&mut module, class, 1, "dtor");

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            echo_str(&mut b, before_data);
            let class_data = module.data.intern_class_name(class);
            let obj = emit_object_new(&mut b, class, class_data);
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "beforedtor");
        }
    }

    /// Owned object locals are released by both ordinary-function and main
    /// epilogues, so destructors run before returning to the caller and at
    /// command shutdown even without an explicit EIR `Release`.
    #[test]
    fn destructor_runs_for_owned_locals_at_every_epilogue() {
        let mut module = Module::new(Target::wasm());
        let class = "P6eScope";
        let work_data = module.data.intern_string("work");
        let after_data = module.data.intern_string("after");
        let done_data = module.data.intern_string("done");
        let class_data = module.data.intern_class_name(class);
        let worker_name = module.data.intern_function_name("worker");
        register_dtor_class(&mut module, class, 1, "dtor");

        let mut worker = Function::new("worker".to_string(), IrType::Void, PhpType::Void);
        let worker_slot = worker.add_local(
            Some("job".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut worker);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            echo_str(&mut builder, work_data);
            let object = emit_object_new(&mut builder, class, class_data);
            builder.emit_store_local(worker_slot, object);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(worker);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        let main_slot = main.add_local(
            Some("current".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let _ = builder.emit(
                Op::Call,
                Vec::new(),
                Some(Immediate::Data(worker_name)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            echo_str(&mut builder, after_data);
            let object = emit_object_new(&mut builder, class, class_data);
            builder.emit_store_local(main_slot, object);
            echo_str(&mut builder, done_data);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(output) = run_main(&module) {
            assert_eq!(output, "workdtorafterdonedtor");
        }
    }

    /// Verifies ownership-neutral `Move`/`Borrow` wrappers do not hide the local
    /// slot moved out by a return. The caller must own the object until its
    /// explicit release, so each destructor runs after the caller's marker.
    #[test]
    fn returned_local_through_move_or_borrow_survives_callee_cleanup() {
        let mut module = Module::new(Target::wasm());
        let class = "ForwardedReturn";
        let class_data = module.data.intern_class_name(class);
        register_dtor_class(&mut module, class, 1, "D");

        let mut callees = Vec::new();
        for (name, forwarding) in [
            ("return_through_move", Op::Move),
            ("return_through_borrow", Op::Borrow),
        ] {
            let call_name = module.data.intern_function_name(name);
            callees.push(call_name);
            let mut function = Function::new(
                name.to_string(),
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let object_slot = function.add_local(
                Some("object".to_string()),
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
                LocalKind::PhpLocal,
            );
            {
                let mut builder = Builder::new(&mut function);
                let entry = builder.create_named_block("entry", Vec::new());
                builder.set_entry(entry);
                builder.position_at_end(entry);
                let object = emit_object_new(&mut builder, class, class_data);
                builder.emit_store_local(object_slot, object);
                let loaded = builder.emit_load_local(
                    object_slot,
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object(class.to_string()),
                );
                let forwarded = builder
                    .emit(
                        forwarding,
                        vec![loaded],
                        None,
                        IrType::Heap(IrHeapKind::Object),
                        PhpType::Object(class.to_string()),
                        Ownership::Borrowed,
                    )
                    .expect("forwarded return value");
                builder.terminate(Terminator::Return {
                    value: Some(forwarded),
                });
            }
            module.add_function(function);
        }

        let marker = module.data.intern_string("A");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            for call_name in callees {
                let result = builder
                    .emit(
                        Op::Call,
                        Vec::new(),
                        Some(Immediate::Data(call_name)),
                        IrType::Heap(IrHeapKind::Object),
                        PhpType::Object(class.to_string()),
                        Ownership::Owned,
                    )
                    .expect("object-returning call");
                echo_str(&mut builder, marker);
                let _ = builder.emit(
                    Op::Release,
                    vec![result],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
            }
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some(output) = run_main(&module) {
            assert_eq!(output, "ADAD");
        }
    }

    /// `__destruct` reads `$this->x` (set to 42 by the ctor) and echoes it -> "42".
    /// Verifies ordering: the destructor runs BEFORE the gc_desc property walk, so the
    /// property is still intact and readable in the body.
    #[test]
    fn destructor_reads_prop_before_walk() {
        let class = "P6eB";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let prop_data = module.data.intern_string("x");
        // One int property x (no default) + a declared __construct(int $v) + __destruct.
        let mut ci = test_class_info(1, vec![("x".to_string(), PhpType::Int)], vec![None], false);
        let ctor_key = crate::names::php_symbol_key("__construct");
        ci.methods.insert(ctor_key.clone(), ctor_sig(&[("v", PhpType::Int)]));
        ci.method_impl_classes.insert(ctor_key, class.to_string());
        let destruct_key = crate::names::php_symbol_key("__destruct");
        ci.methods.insert(destruct_key.clone(), method_sig(&[], PhpType::Void));
        ci.method_impl_classes.insert(destruct_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        // P6eB::__construct(this, int $v): $this->x = $v.
        let mut ctor = Function::new(format!("{}::__construct", class), IrType::Void, PhpType::Void);
        ctor.flags.is_method = true;
        ctor.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Object),
            php_type: PhpType::Object(class.to_string()),
            by_ref: false,
            variadic: false,
        });
        ctor.params.push(FunctionParam {
            name: "v".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
        let this_slot = ctor.add_local(
            Some("this".to_string()),
            IrType::Heap(IrHeapKind::Object),
            PhpType::Object(class.to_string()),
            LocalKind::PhpLocal,
        );
        let v_slot = ctor.add_local(Some("v".to_string()), IrType::I64, PhpType::Int, LocalKind::PhpLocal);
        {
            let mut b = Builder::new(&mut ctor);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let this = b.emit_load_local(
                this_slot,
                IrType::Heap(IrHeapKind::Object),
                PhpType::Object(class.to_string()),
            );
            let v = b.emit_load_local(v_slot, IrType::I64, PhpType::Int);
            emit_prop_set(&mut b, this, prop_data, v);
            b.terminate(Terminator::Return { value: None });
        }
        module.class_methods.push(ctor);

        // P6eB::__destruct(this): echo $this->x (PropGet int -> echo i64).
        module.class_methods.push(instance_method_fn(
            class,
            "__destruct",
            IrType::Void,
            PhpType::Void,
            |b, this| {
                let x = emit_prop_get(b, this, prop_data, IrType::I64, PhpType::Int);
                let _ = b.emit(
                    Op::EchoValue,
                    vec![x],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                );
                None
            },
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let arg = b.emit_const_i64(42);
            let obj = emit_object_new_with_args(&mut b, class, class_data, vec![arg]);
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "42");
        }
    }

    /// `P6eDer extends P6eBase` (no own `__destruct`); releasing a `P6eDer` instance runs
    /// the inherited `P6eBase::__destruct`. Verifies arm resolution via `method_impl_classes`:
    /// the `P6eDer` arm points at `fn_P6eBase____destruct` (the ancestor's symbol).
    #[test]
    fn destructor_inherited_runs_ancestor() {
        let base = "P6eBase";
        let der = "P6eDer";
        let mut module = Module::new(Target::wasm());
        let base_dtor_data = module.data.intern_string("base_dtor");
        let destruct_key = crate::names::php_symbol_key("__destruct");

        // Base (id 1): declares __destruct (impl = self).
        let mut base_ci = test_class_info(1, vec![], vec![], false);
        base_ci.methods.insert(destruct_key.clone(), method_sig(&[], PhpType::Void));
        base_ci.method_impl_classes.insert(destruct_key.clone(), base.to_string());
        module.class_infos.insert(base.to_string(), base_ci);

        // Der (id 2): inherits __destruct (impl = Base, no own method entry).
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        der_ci.method_impl_classes.insert(destruct_key, base.to_string());
        module.class_infos.insert(der.to_string(), der_ci);

        module.class_methods.push(instance_method_fn(
            base,
            "__destruct",
            IrType::Void,
            PhpType::Void,
            move |b, _this| {
                echo_str(b, base_dtor_data);
                None
            },
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let der_data = module.data.intern_class_name(der);
            let obj = emit_object_new(&mut b, der, der_data);
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "base_dtor");
        }
    }

    /// `P6eC::__destruct` does `$this->self = $this` (a property of type `Object(P6eC)`,
    /// gc_desc tag 6 so the walk decrefs it). The PropSet increfs `$this`; without the
    /// bit-31 reentrancy guard the subsequent walk decref would take rc 1->0, re-enter the
    /// free path, and re-run the destructor (infinite recursion -> stack trap). With bit-31
    /// the refcount stays in `0x8000_0000+`, the walk decref lands on the keep path, and
    /// the destructor runs exactly once. Load-bearing for the bit-31 guard.
    #[test]
    fn destructor_self_ref_in_body_no_recurse() {
        let class = "P6eC";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let self_prop_data = module.data.intern_string("self");
        let dtor_data = module.data.intern_string("dtor");
        let destruct_key = crate::names::php_symbol_key("__destruct");
        // One property `self` of type Object(P6eC) (gc_desc tag 6, walked + decref'd).
        let mut ci = test_class_info(
            1,
            vec![("self".to_string(), PhpType::Object(class.to_string()))],
            vec![None],
            false,
        );
        ci.methods.insert(destruct_key.clone(), method_sig(&[], PhpType::Void));
        ci.method_impl_classes.insert(destruct_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);

        module.class_methods.push(instance_method_fn(
            class,
            "__destruct",
            IrType::Void,
            PhpType::Void,
            move |b, this| {
                // $this->self = $this: PropSet retains the incoming $this (incref).
                emit_prop_set(b, this, self_prop_data, this);
                echo_str(b, dtor_data);
                None
            },
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "dtor");
        }
    }

    /// `P6eQ` has no `__destruct`; releasing an instance falls through the dispatch
    /// ladder (no arm), leaves the refcount untouched, walks the (scalar) properties,
    /// and frees cleanly. Verifies the no-destructor fall-through + that rc is not
    /// poisoned and no spurious output is produced.
    #[test]
    fn no_destructor_released_cleanly() {
        let class = "P6eQ";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let ok_data = module.data.intern_string("ok");
        // One int property (gc_desc tag 0, skipped by the walk); no __destruct.
        let ci = test_class_info(1, vec![("n".to_string(), PhpType::Int)], vec![None], false);
        module.class_infos.insert(class.to_string(), ci);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            echo_str(&mut b, ok_data);
            let obj = emit_object_new(&mut b, class, class_data);
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "ok");
        }
    }

    /// `$o->__destruct()` (explicit MethodCall, P6d path) echoes `"x"`, then the scope-end
    /// release runs `__destruct` again (echoes `"x"`) -> "xx". Verifies `__destruct` is an
    /// ordinary dispatchable method (vtable slot, not special-cased) AND that an explicit
    /// call does not suppress the GC destructor on release (PHP semantics).
    #[test]
    fn explicit_destruct_then_gc_both_run() {
        let class = "P6eR";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let destruct_data = module.data.intern_string("__destruct");
        let x_data = module.data.intern_string("x");
        let destruct_key = crate::names::php_symbol_key("__destruct");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(destruct_key.clone(), method_sig(&[], PhpType::Void));
        ci.method_impl_classes.insert(destruct_key.clone(), class.to_string());
        // __destruct is a non-private instance method: it gets a vtable slot so the
        // explicit MethodCall dispatches through the P6d stub.
        ci.vtable_slots.insert(destruct_key, 0);
        module.class_infos.insert(class.to_string(), ci);

        module.class_methods.push(instance_method_fn(
            class,
            "__destruct",
            IrType::Void,
            PhpType::Void,
            move |b, _this| {
                echo_str(b, x_data);
                None
            },
        ));

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            // Explicit $o->__destruct() via the vtable dispatch stub. Built inline
            // (not via `emit_method_call`) because `__destruct` returns void and
            // `Builder::emit` legitimately returns `None` for a void result.
            let _ = b.emit(
                Op::MethodCall,
                vec![obj],
                Some(Immediate::Data(destruct_data)),
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            // Scope-end release: GC runs __destruct again.
            let _ = b.emit(
                Op::Release,
                vec![obj],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "xx");
        }
    }

    // ----- P6f: instanceof + get_class + mixed-object dispatch -----

    /// Registers an interface named `name` with the given `interface_id` and no
    /// members, so `classify_named_target` resolves it to `(interface_id, 1)` and
    /// `emit_class_metadata_tables` can build its interface block for any class
    /// listing it in `ClassInfo.interfaces`.
    fn register_interface(module: &mut Module, name: &str, interface_id: u64) {
        module.interface_infos.insert(
            name.to_string(),
            InterfaceInfo {
                interface_id,
                declaration_span: Span::dummy(),
                parents: Vec::new(),
                properties: HashMap::new(),
                property_order: Vec::new(),
                constant_order: Vec::new(),
                method_decls: Vec::new(),
                methods: HashMap::new(),
                late_static_method_returns: HashMap::new(),
                method_declaring_interfaces: HashMap::new(),
                method_order: Vec::new(),
                method_slots: HashMap::new(),
                static_methods: HashMap::new(),
                late_static_static_method_returns: HashMap::new(),
                static_method_declaring_interfaces: HashMap::new(),
                static_method_order: Vec::new(),
                constants: HashMap::new(),
                constant_types: HashMap::new(),
                constant_declaring_interfaces: HashMap::new(),
                final_constants: HashSet::new(),
                reflection_hidden: false,
            },
        );
    }

    /// Emits `value instanceof TargetClass` (Op::InstanceOf): the immediate is the
    /// interned class-name data id, the operand is the value. Returns the Bool (I64)
    /// result value id.
    fn emit_instanceof(b: &mut Builder, value: ValueId, class_name_data: DataId) -> ValueId {
        b.emit(
            Op::InstanceOf,
            vec![value],
            Some(Immediate::Data(class_name_data)),
            IrType::I64,
            PhpType::Bool,
            Ownership::NonHeap,
        )
        .expect("InstanceOf lowers")
    }

    /// Emits `value instanceof target` (Op::InstanceOfDynamic): operands are
    /// `[value, target]`, no immediate. Returns the Bool (I64) result value id.
    fn emit_instanceof_dynamic(b: &mut Builder, value: ValueId, target: ValueId) -> ValueId {
        b.emit(
            Op::InstanceOfDynamic,
            vec![value, target],
            None,
            IrType::I64,
            PhpType::Bool,
            Ownership::NonHeap,
        )
        .expect("InstanceOfDynamic lowers")
    }

    /// Emits `get_class(...operands)` through its typed runtime target. The retained
    /// data-id parameter keeps existing test setup uniform while the instruction uses
    /// the current EIR runtime-call contract.
    fn emit_get_class(
        b: &mut Builder,
        _get_class_data: DataId,
        operands: Vec<ValueId>,
    ) -> ValueId {
        b.emit(
            Op::RuntimeCall,
            operands,
            Some(Immediate::RuntimeCall(
                RuntimeCallTarget::ProfiledFunction {
                    target: RuntimeFnId::GetClass,
                    strict_php: true,
                    arguments: crate::ir::RuntimeArgumentLayout::Values,
                    strict_types: None,
                },
            )),
            IrType::Str,
            PhpType::Str,
            Ownership::NonHeap,
        )
        .expect("get_class lowers")
    }

    /// Emits `receiver?->method(args...)` (Op::NullsafeMethodCall): operands are
    /// `[receiver, args...]`, the immediate is the interned method-name string.
    fn emit_nullsafe_method_call(
        b: &mut Builder,
        receiver: ValueId,
        method_data: DataId,
        args: Vec<ValueId>,
        result_ir: IrType,
        result_php: PhpType,
    ) -> ValueId {
        let mut operands = vec![receiver];
        operands.extend(args);
        b.emit(
            Op::NullsafeMethodCall,
            operands,
            Some(Immediate::Data(method_data)),
            result_ir,
            result_php,
            Ownership::Owned,
        )
        .expect("NullsafeMethodCall lowers")
    }

    /// Emits `receiver?->prop` (Op::NullsafePropGet): operands are `[receiver]`, the
    /// immediate is the interned property-name string. The result is always a `Mixed`
    /// cell (`Heap(IrHeapKind::Mixed)`), matching the EIR lowering.
    fn emit_nullsafe_prop_get(b: &mut Builder, receiver: ValueId, prop_data: DataId) -> ValueId {
        b.emit(
            Op::NullsafePropGet,
            vec![receiver],
            Some(Immediate::Data(prop_data)),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            Ownership::Owned,
        )
        .expect("NullsafePropGet lowers")
    }

    /// Boxes `value` into a Mixed/Union cell (Op::MixedBox) with the given result PHP
    /// type, returning the cell value id. Used to build mixed/union receivers.
    fn box_into_mixed(b: &mut Builder, value: ValueId, result_php: PhpType) -> ValueId {
        b.emit(
            Op::MixedBox,
            vec![value],
            None,
            IrType::Heap(IrHeapKind::Mixed),
            result_php,
            Ownership::Owned,
        )
        .expect("MixedBox lowers")
    }

    /// Echoes a Bool value between two string markers so false (which prints nothing)
    /// is distinguishable from true ("1"): `[` + bool + `]` -> "[1]" or "[]".
    fn echo_bool_bracketed(b: &mut Builder, open: DataId, val: ValueId, close: DataId) {
        echo_str(b, open);
        let _ = b.emit(
            Op::EchoValue,
            vec![val],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        echo_str(b, close);
    }

    /// Registers a single class `class` (id `class_id`) with one 0-arg instance method
    /// `method` returning `ret_php`/`ret_ir`, implemented by `class` itself (direct call,
    /// no vtable slot), and pushes the matching instance method `Function` built by
    /// `body`. Returns the class-name and method-name data ids.
    fn class_with_method(
        module: &mut Module,
        class: &str,
        class_id: u64,
        method: &str,
        ret_ir: IrType,
        ret_php: PhpType,
        body: impl FnOnce(&mut Builder, ValueId) -> Option<ValueId>,
    ) -> (DataId, DataId) {
        let class_data = module.data.intern_class_name(class);
        let method_data = module.data.intern_string(method);
        let method_key = crate::names::php_symbol_key(method);
        let mut ci = test_class_info(class_id, vec![], vec![], false);
        ci.methods.insert(method_key.clone(), method_sig(&[], ret_php.clone()));
        ci.method_impl_classes.insert(method_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        module.class_methods.push(instance_method_fn(class, method, ret_ir, ret_php, body));
        (class_data, method_data)
    }

    /// `new P() instanceof P` -> "[1]". The runtime class id of a P instance matches
    /// the named P target, so `__rt_instanceof` returns true on the first walk step.
    #[test]
    fn instanceof_self_returns_true() {
        let class = "P6fIA";
        let mut module = Module::new(Target::wasm());
        let (class_data, _) = class_with_method(&mut module, class, 1, "m", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(0)));
        let target_data = module.data.intern_class_name(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `new Q() instanceof P` (Q extends P) -> "[1]". The walk reads Q's class id (no
    /// match), then its parent P (match), so `__rt_instanceof` returns true.
    #[test]
    fn instanceof_subclass_returns_true() {
        let base = "P6fIB";
        let der = "P6fIBd";
        let mut module = Module::new(Target::wasm());
        let target_data = module.data.intern_class_name(base);
        let der_data = module.data.intern_class_name(der);
        module.class_infos.insert(base.to_string(), test_class_info(1, vec![], vec![], false));
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        module.class_infos.insert(der.to_string(), der_ci);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, der, der_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `new P() instanceof Q` (unrelated) -> "[]". The walk exhausts P's parent chain
    /// (-1 root) without matching Q, so `__rt_instanceof` returns false.
    #[test]
    fn instanceof_unrelated_returns_false() {
        let a = "P6fIC";
        let b = "P6fICx";
        let mut module = Module::new(Target::wasm());
        let a_data = module.data.intern_class_name(a);
        module.class_infos.insert(a.to_string(), test_class_info(1, vec![], vec![], false));
        module.class_infos.insert(b.to_string(), test_class_info(2, vec![], vec![], false));
        let target_data = module.data.intern_class_name(b);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, a, a_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `new P() instanceof I` where P implements I -> "[1]". The interface scan finds
    /// `iface_id == I` in P's interface block on the first walk step.
    #[test]
    fn instanceof_interface_returns_true() {
        let class = "P6fID";
        let iface = "P6fID_I";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        register_interface(&mut module, iface, 100);
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.interfaces = vec![iface.to_string()];
        module.class_infos.insert(class.to_string(), ci);
        let target_data = module.data.intern_class_name(iface);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `new Q() instanceof I` where Q extends P and P implements I -> "[1]". Q's
    /// interface block is self-contained (transitive flatten), so the scan matches on
    /// the first walk step even before reaching P.
    #[test]
    fn instanceof_inherited_interface_returns_true() {
        let base = "P6fIE";
        let der = "P6fIEd";
        let iface = "P6fIE_I";
        let mut module = Module::new(Target::wasm());
        let der_data = module.data.intern_class_name(der);
        register_interface(&mut module, iface, 101);
        let mut base_ci = test_class_info(1, vec![], vec![], false);
        base_ci.interfaces = vec![iface.to_string()];
        module.class_infos.insert(base.to_string(), base_ci);
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        der_ci.interfaces = vec![iface.to_string()];
        module.class_infos.insert(der.to_string(), der_ci);
        let target_data = module.data.intern_class_name(iface);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, der, der_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `new P() instanceof NoSuchClass` (unregistered name) -> "[]". An unknown target
    /// name resolves to no `(target_id, kind)`, so the lowerer emits a compile-time
    /// false (no runtime call, no trap).
    #[test]
    fn instanceof_unknown_target_returns_false() {
        let class = "P6fIF";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name("P6fIF_NoSuch");
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_instanceof(&mut b, obj, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `7 instanceof P` (scalar receiver) -> "[]". A non-object/non-mixed receiver is
    /// a compile-time false (the lowerer never calls the runtime).
    #[test]
    fn instanceof_scalar_receiver_returns_false() {
        let class = "P6fIG";
        let mut module = Module::new(Target::wasm());
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(7);
            let r = emit_instanceof(&mut b, n, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// A mixed receiver holding a P object: `$mixed instanceof P` -> "[1]".
    /// `__rt_mixed_instanceof` unboxes the object payload and delegates to
    /// `__rt_instanceof`, which matches on the first walk step.
    #[test]
    fn instanceof_mixed_object_returns_true() {
        let class = "P6fIH";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let r = emit_instanceof(&mut b, mixed, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// A mixed receiver holding an int: `$mixed instanceof P` -> "[]". The unboxed tag
    /// is not 6 (object), so `__rt_mixed_instanceof` returns false without delegating.
    #[test]
    fn instanceof_mixed_nonobject_returns_false() {
        let class = "P6fIHx";
        let mut module = Module::new(Target::wasm());
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(9);
            let mixed = box_into_mixed(&mut b, n, PhpType::Mixed);
            let r = emit_instanceof(&mut b, mixed, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `$x instanceof $y` where both are P objects -> "[1]". The dynamic target's
    /// class id (read from `[y+0]`) matches the value's class id on the first walk step.
    #[test]
    fn instanceof_dynamic_object_target_matches() {
        let class = "P6fII";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let value = emit_object_new(&mut b, class, class_data);
            let target = emit_object_new(&mut b, class, class_data);
            let r = emit_instanceof_dynamic(&mut b, value, target);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `$x instanceof $y` where the target is a mixed cell holding a P object ->
    /// "[1]". The dynamic target unboxes to an object payload, reads its class id, and
    /// matches the value's class id.
    #[test]
    fn instanceof_dynamic_mixed_target_object_matches() {
        let class = "P6fIJ";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let value = emit_object_new(&mut b, class, class_data);
            let target_obj = emit_object_new(&mut b, class, class_data);
            let target = box_into_mixed(&mut b, target_obj, PhpType::Mixed);
            let r = emit_instanceof_dynamic(&mut b, value, target);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `$x instanceof 5` (scalar target) -> "[]". A scalar target is a compile-time
    /// false (the lowerer emits no runtime call).
    #[test]
    fn instanceof_dynamic_scalar_target_returns_false() {
        let class = "P6fIK";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let value = emit_object_new(&mut b, class, class_data);
            let scalar_target = b.emit_const_i64(5);
            let r = emit_instanceof_dynamic(&mut b, value, scalar_target);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `$x instanceof "P6fIL"` (string target naming the class) -> "[1]". The
    /// `__instanceof_target_entries` table holds a row for `P6fIL` (plain + `\P6fIL`),
    /// `__rt_instanceof_lookup` resolves the string to `(target_id=1, kind=0)`, and
    /// `__rt_instanceof` matches the object's own class id.
    #[test]
    fn instanceof_dynamic_string_target_matches() {
        let class = "P6fIL";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let name = module.data.intern_string(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let value = emit_object_new(&mut b, class, class_data);
            let target = b.emit_const_str(name);
            let r = emit_instanceof_dynamic(&mut b, value, target);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `$x instanceof "P6fZZ"` (string target naming an unrelated class) -> "[]". The
    /// lookup table has no row for `P6fZZ`, so `__rt_instanceof_lookup` returns
    /// `(0, 0, 0)` (no match) and the dynamic instanceof short-circuits to false.
    #[test]
    fn instanceof_dynamic_string_target_unrelated_returns_false() {
        let class = "P6fIU";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let name = module.data.intern_string("P6fZZ");
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let value = emit_object_new(&mut b, class, class_data);
            let target = b.emit_const_str(name);
            let r = emit_instanceof_dynamic(&mut b, value, target);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `get_class(new P())` -> "P". `__rt_class_name_by_obj` reads the runtime class id
    /// and looks up the name table row.
    #[test]
    fn get_class_object_returns_class_name() {
        let class = "P6fGC";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let get_class_data = module.data.intern_function_name("get_class");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let name = emit_get_class(&mut b, get_class_data, vec![obj]);
            let _ = b.emit(
                Op::EchoValue,
                vec![name],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, class);
        }
    }

    /// `get_class(new Q())` where Q extends P -> "Q" (the runtime class, not the
    /// static one).
    #[test]
    fn get_class_subclass_returns_runtime_class_name() {
        let base = "P6fGCB";
        let der = "P6fGCBd";
        let mut module = Module::new(Target::wasm());
        let der_data = module.data.intern_class_name(der);
        module.class_infos.insert(base.to_string(), test_class_info(1, vec![], vec![], false));
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        module.class_infos.insert(der.to_string(), der_ci);
        let get_class_data = module.data.intern_function_name("get_class");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, der, der_data);
            let name = emit_get_class(&mut b, get_class_data, vec![obj]);
            let _ = b.emit(
                Op::EchoValue,
                vec![name],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, der);
        }
    }

    /// Verifies the zero-argument `get_class()` form stays behind the capability
    /// gate until its PHP-version-sensitive deprecation behavior is implemented.
    #[test]
    fn get_class_no_arg_in_method_is_rejected_before_lowering() {
        let class = "P6fGCL";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_class_data = module.data.intern_function_name("get_class");
        let who_key = crate::names::php_symbol_key("who");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(who_key.clone(), method_sig(&[], PhpType::Str));
        ci.method_impl_classes.insert(who_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        // P::who(this): return get_class() (0-arg lexical form).
        module.class_methods.push(instance_method_fn(class, "who", IrType::Str, PhpType::Str, |b, _| {
            Some(emit_get_class(b, get_class_data, Vec::new()))
        }));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let who_data = module.data.intern_string("who");
            let r = emit_method_call(&mut b, obj, who_data, vec![], IrType::Str, PhpType::Str);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let error =
            generate(&module, Emit::Executable).expect_err("zero-argument get_class must fail");
        assert!(
            error
                .to_string()
                .contains("unsupported runtime function get_class"),
            "{error}"
        );
    }

    /// Verifies top-level zero-argument `get_class()` is rejected instead of
    /// returning an empty string where PHP raises an `Error`.
    #[test]
    fn get_class_no_arg_outside_method_is_rejected_before_lowering() {
        let mut module = Module::new(Target::wasm());
        let get_class_data = module.data.intern_function_name("get_class");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let open = b.emit_const_str(module.data.intern_string("["));
            let _ = b.emit(
                Op::EchoValue,
                vec![open],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let name = emit_get_class(&mut b, get_class_data, Vec::new());
            let _ = b.emit(
                Op::EchoValue,
                vec![name],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            let close = b.emit_const_str(module.data.intern_string("]"));
            let _ = b.emit(
                Op::EchoValue,
                vec![close],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let error =
            generate(&module, Emit::Executable).expect_err("top-level get_class must fail");
        assert!(
            error
                .to_string()
                .contains("unsupported runtime function get_class"),
            "{error}"
        );
    }

    /// Verifies `get_class(7)` is rejected instead of returning an empty string;
    /// PHP requires a `TypeError` for a non-object operand.
    #[test]
    fn get_class_non_object_is_rejected_before_lowering() {
        let mut module = Module::new(Target::wasm());
        let get_class_data = module.data.intern_function_name("get_class");
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            echo_str(&mut b, open);
            let n = b.emit_const_i64(7);
            let name = emit_get_class(&mut b, get_class_data, vec![n]);
            let _ = b.emit(
                Op::EchoValue,
                vec![name],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            echo_str(&mut b, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let error =
            generate(&module, Emit::Executable).expect_err("non-object get_class must fail");
        assert!(
            error
                .to_string()
                .contains("unsupported runtime function get_class"),
            "{error}"
        );
    }

    /// `get_class($mixed)` (a Mixed operand) is admitted: the lowering unboxes the cell and
    /// answers by payload tag — object pointer through `__rt_class_name_by_obj`, closure
    /// through the settled name, anything else as the fatal the audit's code 45 carries.
    /// A mixed holding an int therefore lowers and fails only at run time, like php.
    #[test]
    fn get_class_mixed_operand_lowers_tag_ladder() {
        let mut module = Module::new(Target::wasm());
        let get_class_data = module.data.intern_function_name("get_class");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(7);
            let mixed = box_into_mixed(&mut b, n, PhpType::Mixed);
            let _ = emit_get_class(&mut b, get_class_data, vec![mixed]);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let wat = generate(&module, Emit::Executable)
            .expect("get_class on a mixed operand is admitted");
        assert!(wat.contains("__rt_class_name_by_obj"), "{wat}");
    }

    /// A method call on a Mixed receiver holding a P object dispatches to P::get and
    /// echoes "7". The class-id if-ladder unboxes the object, matches P's class id, and
    /// takes the direct call (non-virtual method). The concrete Int result is stored
    /// straight into the Int result slot (no boxing).
    #[test]
    fn mixed_method_call_dispatches_to_object() {
        let class = "P6fMM";
        let mut module = Module::new(Target::wasm());
        let (class_data, get_data) = class_with_method(&mut module, class, 1, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(7)));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let r = emit_method_call(&mut b, mixed, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// A Mixed integer passed through an otherwise valid dynamic method-call
    /// site raises a PHP-style fatal with status 255 instead of a raw Core trap.
    #[test]
    fn mixed_method_call_on_integer_raises_php_fatal() {
        let class = "P6fMMFatal";
        let mut module = Module::new(Target::wasm());
        let (_, method_data) = class_with_method(
            &mut module,
            class,
            1,
            "value",
            IrType::I64,
            PhpType::Int,
            |builder, _| Some(builder.emit_const_i64(7)),
        );
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let integer = builder.emit_const_i64(1);
            let receiver = box_into_mixed(&mut builder, integer, PhpType::Mixed);
            let _ = emit_method_call(
                &mut builder,
                receiver,
                method_data,
                vec![],
                IrType::I64,
                PhpType::Int,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some((status, stderr)) = run_main_failure(&module) {
            assert_eq!(status, Some(255));
            assert_eq!(
                stderr,
                "PHP Fatal error: Uncaught Error: Call to a member function value() on int\n"
            );
        }
    }

    /// A Mixed object whose runtime class lacks the requested method reports
    /// that concrete class and method instead of hitting the dispatch fallthrough.
    #[test]
    fn mixed_undefined_method_raises_php_fatal() {
        let defining_class = "P6fMMDefines";
        let missing_class = "P6fMMMissing";
        let mut module = Module::new(Target::wasm());
        let (_, method_data) = class_with_method(
            &mut module,
            defining_class,
            1,
            "value",
            IrType::I64,
            PhpType::Int,
            |builder, _| Some(builder.emit_const_i64(7)),
        );
        let missing_class_data = module.data.intern_class_name(missing_class);
        module.class_infos.insert(
            missing_class.to_string(),
            test_class_info(2, vec![], vec![], false),
        );
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let object = emit_object_new(&mut builder, missing_class, missing_class_data);
            let receiver = box_into_mixed(&mut builder, object, PhpType::Mixed);
            let _ = emit_method_call(
                &mut builder,
                receiver,
                method_data,
                vec![],
                IrType::I64,
                PhpType::Int,
            );
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        if let Some((status, stderr)) = run_main_failure(&module) {
            assert_eq!(status, Some(255));
            assert_eq!(
                stderr,
                "PHP Fatal error: Uncaught Error: Call to undefined method P6fMMMissing::value()\n"
            );
        }
    }

    /// A method call on a Union(P) receiver dispatches the same way (Union routes to
    /// the mixed class-id ladder), echoing "7".
    #[test]
    fn union_method_call_dispatches_to_object() {
        let class = "P6fMMU";
        let mut module = Module::new(Target::wasm());
        let (class_data, get_data) = class_with_method(&mut module, class, 1, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(7)));
        let union_ty = PhpType::Union(vec![PhpType::Object(class.to_string()), PhpType::Void]);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, union_ty);
            let r = emit_method_call(&mut b, mixed, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// A mixed-method call whose callee returns a string, with a Mixed result slot,
    /// boxes the string return into a Mixed cell (tag 1, persisted copy) and echoes it.
    /// Exercises `box_call_result_into_mixed`'s Str arm and `__rt_mixed_write_stdout`'s
    /// tag-1 path.
    #[test]
    fn mixed_method_call_refcounted_string_return_boxes_and_echoes() {
        let class = "P6fMMR";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        // Declared return is Str: the runtime mixed-cell tag is derived from the
        // callee's declared return type (string -> tag 1), not the result slot.
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Str));
        ci.method_impl_classes.insert(get_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        // P::get(this): return an OWNED heap string (Acquire persists "hi" into a
        // kind-1 heap block, rc 1). The lowerer boxes the Str return into a Mixed cell
        // (from_value persists its own copy) and then releases the callee's owned
        // source via __rt_decref_any — so the heap source is actually freed, not a
        // no-op on a static literal. Echoing "hi" proves the release targets the
        // source, not the cell's copy (which would echo freed memory).
        let hi_data = module.data.intern_string("hi");
        module.class_methods.push(instance_method_fn(class, "get", IrType::Str, PhpType::Str,
            move |b, _| {
                let s = b.emit_const_str(hi_data);
                b.emit(Op::Acquire, vec![s], None, IrType::Str, PhpType::Str, Ownership::Owned)
            }));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let r = emit_method_call(&mut b, mixed, get_data, vec![], IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hi");
        }
    }

    /// A mixed-method call with a virtual (overridden) method dispatches through the
    /// introducer's stub: a P6fMMDer object (Mixed-boxed) prints the override (999).
    #[test]
    fn mixed_method_call_dispatches_virtual_override() {
        let base = "P6fMMDb";
        let der = "P6fMMDd";
        let mut module = Module::new(Target::wasm());
        let der_data = module.data.intern_class_name(der);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        // Base introduces the virtual slot (index 0); not final.
        let mut base_ci = test_class_info(1, vec![], vec![], false);
        base_ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        base_ci.method_impl_classes.insert(get_key.clone(), base.to_string());
        base_ci.vtable_slots.insert(get_key.clone(), 0);
        module.class_infos.insert(base.to_string(), base_ci);
        // Der inherits the slot (index 0), overrides get.
        let mut der_ci = test_class_info(2, vec![], vec![], false);
        der_ci.parent = Some(base.to_string());
        der_ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        der_ci.method_impl_classes.insert(get_key.clone(), der.to_string());
        der_ci.vtable_slots.insert(get_key, 0);
        module.class_infos.insert(der.to_string(), der_ci);
        module.class_methods.push(instance_method_fn(base, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(100))));
        module.class_methods.push(instance_method_fn(der, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(999))));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, der, der_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let r = emit_method_call(&mut b, mixed, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "999");
        }
    }

    /// A nullsafe method call on a non-nullable Object receiver delegates to the plain
    /// method-call path (the single-class `?->` call branch), echoing "7".
    #[test]
    fn nullsafe_on_object_receiver_dispatches() {
        let class = "P6fNS";
        let mut module = Module::new(Target::wasm());
        let (class_data, get_data) = class_with_method(&mut module, class, 1, "get", IrType::I64, PhpType::Int,
            |b, _| Some(b.emit_const_i64(7)));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let r = emit_nullsafe_method_call(&mut b, obj, get_data, vec![], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// `$mixed?->get()` where the mixed cell holds a P object dispatches (tag 6) and
    /// boxes the string return into the Mixed result slot, echoing "hi".
    #[test]
    fn nullsafe_on_mixed_object_dispatches() {
        let class = "P6fNSM";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        // Declared return is Str so the box tag is 1 (string); the result slot is Mixed.
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Str));
        ci.method_impl_classes.insert(get_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        let hi_data = module.data.intern_string("hi");
        module.class_methods.push(instance_method_fn(class, "get", IrType::Str, PhpType::Str,
            move |b, _| Some(b.emit_const_str(hi_data))));
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            echo_str(&mut b, open);
            let r = emit_nullsafe_method_call(&mut b, mixed, get_data, vec![], IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            echo_str(&mut b, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[hi]");
        }
    }

    /// `$mixed?->get()` where the mixed cell holds null returns a boxed null (tag 8),
    /// which prints nothing, so the bracketed output is "[]". Exercises the nullsafe
    /// null path and the null->tag-8 boxing in `__rt_mixed_from_value`.
    #[test]
    fn nullsafe_on_mixed_null_returns_null() {
        let class = "P6fNSN";
        let mut module = Module::new(Target::wasm());
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        // Declared return Str so the (never-executed) tag==6 branch codegens a tag-1
        // box; the null path (tag 8) is taken at runtime and returns a boxed null.
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Str));
        ci.method_impl_classes.insert(get_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        // The method body must exist even though the null path never calls it: the
        // lowerer still resolves the candidate callee symbol for the tag==6 branch.
        let hi_data = module.data.intern_string("hi");
        module.class_methods.push(instance_method_fn(class, "get", IrType::Str, PhpType::Str,
            move |b, _| Some(b.emit_const_str(hi_data))));
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            // Box a null (ConstNull -> tag 8) into a Mixed cell.
            let null = b.emit_const_null();
            let mixed = box_into_mixed(&mut b, null, PhpType::Mixed);
            echo_str(&mut b, open);
            let r = emit_nullsafe_method_call(&mut b, mixed, get_data, vec![], IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            echo_str(&mut b, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    /// `$mixed?->get()` with a concrete (non-boxed) result slot is rejected: a
    /// heterogeneous `?->` whose result cannot merge null into a concrete slot is
    /// type-unsafe and deferred to P6g, surfacing as `Unsupported`.
    #[test]
    fn nullsafe_mixed_concrete_result_rejected() {
        let class = "P6fNSX";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Int));
        ci.method_impl_classes.insert(get_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            // Concrete Int result slot on a Mixed receiver -> heterogeneous ?-> deferred.
            let _ = emit_nullsafe_method_call(&mut b, mixed, get_data, vec![], IrType::I64, PhpType::Int);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        let err = generate(&module, Emit::Executable)
            .expect_err("nullsafe with a concrete result slot should be rejected");
        assert!(
            err.to_string().contains("P6g") || err.to_string().contains("nullsafe"),
            "unexpected error: {err}"
        );
    }

    /// `instanceof` with the class-metadata stub (no registered classes) is a
    /// compile-time false for a scalar receiver and validates: the empty-table globals
    /// from `emit_class_metadata_stub` let the class runtime no-op safely.
    #[test]
    fn class_metadata_stub_present_validates() {
        let class = "P6fStub";
        let mut module = Module::new(Target::wasm());
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let n = b.emit_const_i64(0);
            // scalar receiver -> compile-time false (no runtime call); the module must
            // still assemble and validate with the class-metadata tables emitted.
            let _ = emit_instanceof(&mut b, n, target_data);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        // Validation only (no wasmer needed): the class-metadata tables and globals
        // must render and assemble for a one-class module.
        let wat = generate(&module, Emit::Executable).expect("module should lower");
        let _ = assemble_and_validate(&wat);
    }

    // ----- P6f coverage gaps: args, float box arm, Union instanceof -----

    /// A mixed-method call with one argument: `$mixed->add(35)` returns `$x + 7` =
    /// 42, echoing "42". Exercises `emit_candidate_call`'s arity gate
    /// (`sig.params.len() + 1 != operand_count`) and the `inst.operands.skip(1)`
    /// argument materialization order (receiver first, then the user arg).
    #[test]
    fn mixed_method_call_with_args_dispatches() {
        let class = "P6fArg";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let add_data = module.data.intern_string("add");
        let add_key = crate::names::php_symbol_key("add");
        let mut ci = test_class_info(1, vec![], vec![], false);
        ci.methods.insert(add_key.clone(), method_sig(&[("x", PhpType::Int)], PhpType::Int));
        ci.method_impl_classes.insert(add_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        // P::add(this, x): return x + 7. The body receives [this, x] as loaded values.
        module.class_methods.push(instance_method_fn_with_args(
            class,
            "add",
            &[("x", IrType::I64, PhpType::Int)],
            IrType::I64,
            PhpType::Int,
            |b, p| {
                let seven = b.emit_const_i64(7);
                b.emit(Op::IAdd, vec![p[1], seven], None, IrType::I64, PhpType::Int, Ownership::NonHeap)
            },
        ));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let arg = b.emit_const_i64(35);
            let r = emit_method_call(&mut b, mixed, add_data, vec![arg], IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "42");
        }
    }

    /// A mixed-method call whose callee returns a float, with a Mixed result slot,
    /// boxes the f64 return into a Mixed cell (tag 2) and echoes it. Exercises
    /// `box_call_result_into_mixed`'s F64 arm (`i64.reinterpret_f64` + push order:
    /// tag, reinterpret lo, 0 hi) and `__rt_mixed_write_stdout`'s tag-2 path.
    #[test]
    fn mixed_method_call_float_return_boxes_and_echoes() {
        let class = "P6fFlt";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let get_data = module.data.intern_string("get");
        let get_key = crate::names::php_symbol_key("get");
        let mut ci = test_class_info(1, vec![], vec![], false);
        // Declared return Float: the box tag is 2 (float), derived from the callee
        // return type; the result slot is Mixed (triggers boxing).
        ci.methods.insert(get_key.clone(), method_sig(&[], PhpType::Float));
        ci.method_impl_classes.insert(get_key, class.to_string());
        module.class_infos.insert(class.to_string(), ci);
        // P::get(this): return 1.5 (IrType::F64).
        module.class_methods.push(instance_method_fn(class, "get", IrType::F64, PhpType::Float, |b, _| {
            Some(b.emit_const_f64(1.5))
        }));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, PhpType::Mixed);
            let r = emit_method_call(&mut b, mixed, get_data, vec![], IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![r],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "1.5");
        }
    }

    /// `instanceof` on a Union(P) receiver holding a P object -> "[1]". Guards the
    /// `PhpType::Union(_)` arm of `lower_instanceof`, which routes to
    /// `__rt_mixed_instanceof` (Union is a boxed Mixed shape).
    #[test]
    fn instanceof_union_receiver_returns_true() {
        let class = "P6fUI";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let union_ty = PhpType::Union(vec![PhpType::Object(class.to_string()), PhpType::Void]);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let mixed = box_into_mixed(&mut b, obj, union_ty);
            let r = emit_instanceof(&mut b, mixed, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[1]");
        }
    }

    /// `null instanceof P` -> "[]". A ConstNull receiver is a compile-time false
    /// (the `_` arm of `lower_instanceof`), matching PHP (`null instanceof P` is false).
    #[test]
    fn instanceof_null_receiver_returns_false() {
        let class = "P6fNL";
        let mut module = Module::new(Target::wasm());
        module.class_infos.insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let target_data = module.data.intern_class_name(class);
        let open = module.data.intern_string("[");
        let close = module.data.intern_string("]");
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let null = b.emit_const_null();
            let r = emit_instanceof(&mut b, null, target_data);
            echo_bool_bracketed(&mut b, open, r, close);
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "[]");
        }
    }

    // ----- P6g: dynamic properties + stdClass + nullsafe property access -----

    /// `new P6gA(); $o->k = "hello"; echo $o->k;` -> "hello". An
    /// `#[\AllowDynamicProperties]` class (no declared slots) stores the undeclared
    /// property `k` in the dyn-prop hash tail and reads it back through the same hash.
    #[test]
    fn dyn_props_string_roundtrip() {
        let class = "P6gA";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let k_data = module.data.intern_string("k");
        let hello_data = module.data.intern_string("hello");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![], vec![], true));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let val = b.emit_const_str(hello_data);
            emit_prop_set(&mut b, obj, k_data, val);
            let got = emit_prop_get(&mut b, obj, k_data, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![got],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "hello");
        }
    }

    /// `$o = new stdClass(); $o->k = 99; echo $o->k;` -> "99". `stdClass` is dynamic by
    /// name (no declared slots, `allow_dynamic_properties` left false); the dyn hash tail
    /// lives at offset 8 (the whole 8-byte payload).
    #[test]
    fn stdclass_dynamic_props_roundtrip() {
        let class = "stdClass";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let k_data = module.data.intern_string("k");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![], vec![], false));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let val = b.emit_const_i64(99);
            emit_prop_set(&mut b, obj, k_data, val);
            let got = emit_prop_get(&mut b, obj, k_data, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![got],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "99");
        }
    }

    /// `$o?->x` on a non-null nullable object holding an ADP object with dyn int `x=7`
    /// -> "7". The receiver unboxes to tag 6 (object); the object arm reads the dyn prop
    /// and boxes it into the Mixed result, which echoes as the integer.
    #[test]
    fn nullsafe_prop_get_object_reads_dyn_prop() {
        let class = "P6gNO";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let x_data = module.data.intern_string("x");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![], vec![], true));
        let union_ty = PhpType::Union(vec![PhpType::Object(class.to_string()), PhpType::Void]);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let v = b.emit_const_i64(7);
            emit_prop_set(&mut b, obj, x_data, v);
            let recv = box_into_mixed(&mut b, obj, union_ty);
            let got = emit_nullsafe_prop_get(&mut b, recv, x_data);
            let _ = b.emit(
                Op::EchoValue,
                vec![got],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// `$o?->x` on a null nullable object -> "" (PHP prints nothing for `echo null`).
    /// The receiver unboxes to tag 8 (null); the null arm boxes a fresh null Mixed cell,
    /// which echoes as the empty string.
    #[test]
    fn nullsafe_prop_get_null_short_circuits() {
        let class = "P6gNN";
        let mut module = Module::new(Target::wasm());
        let _class_data = module.data.intern_class_name(class);
        let x_data = module.data.intern_string("x");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![], vec![], true));
        let union_ty = PhpType::Union(vec![PhpType::Object(class.to_string()), PhpType::Void]);
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let null = b.emit_const_null();
            let recv = box_into_mixed(&mut b, null, union_ty);
            let got = emit_nullsafe_prop_get(&mut b, recv, x_data);
            let _ = b.emit(
                Op::EchoValue,
                vec![got],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "");
        }
    }

    /// `$o->k = mixed_box(7); echo $o->k` -> "7". Exercises the dyn-prop SET MOVE path (RHS
    /// already a Mixed cell, stored directly) plus the balancing post-`__rt_hash_set`
    /// `__rt_decref_any` of the inbound cell temp. Without the balance the cell would leak one
    /// ref per store; with it the hash owns exactly one ref and the moved temp's ref is dropped.
    #[test]
    fn dyn_props_mixed_move_roundtrip() {
        let class = "P6gM";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let k_data = module.data.intern_string("k");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![], vec![], true));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let int_val = b.emit_const_i64(7);
            let mixed_val = box_into_mixed(&mut b, int_val, PhpType::Mixed);
            emit_prop_set(&mut b, obj, k_data, mixed_val);
            let got = emit_prop_get(&mut b, obj, k_data, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![got],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "7");
        }
    }

    /// `new P6gD{int a}; $o->a = 42; $o->k = 99; echo $o->a, " ", $o->k` -> "42 99". Exercises an
    /// ADP class with ONE declared slot (`a` at offset 8) coexisting with the +8 dyn hash tail
    /// (at offset 24): the declared SET/GET use the slot walk, the dyn SET/GET use the hash
    /// tail, and `RT_DECREF_OBJECT` walks the one declared slot then releases the tail
    /// (`n = (size-8) >> 4` truncates the +8, so the tail is freed separately).
    #[test]
    fn dyn_props_alongside_declared_slot() {
        let class = "P6gD";
        let mut module = Module::new(Target::wasm());
        let class_data = module.data.intern_class_name(class);
        let a_data = module.data.intern_string("a");
        let k_data = module.data.intern_string("k");
        let sep_data = module.data.intern_string(" ");
        module
            .class_infos
            .insert(class.to_string(), test_class_info(1, vec![("a".to_string(), PhpType::Int)], vec![None], true));
        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut b = Builder::new(&mut main);
            let entry = b.create_named_block("entry", Vec::new());
            b.set_entry(entry);
            b.position_at_end(entry);
            let obj = emit_object_new(&mut b, class, class_data);
            let a_val = b.emit_const_i64(42);
            emit_prop_set(&mut b, obj, a_data, a_val);
            let k_val = b.emit_const_i64(99);
            emit_prop_set(&mut b, obj, k_data, k_val);
            let a = emit_prop_get(&mut b, obj, a_data, IrType::I64, PhpType::Int);
            let _ = b.emit(
                Op::EchoValue,
                vec![a],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            echo_str(&mut b, sep_data);
            let k = emit_prop_get(&mut b, obj, k_data, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let _ = b.emit(
                Op::EchoValue,
                vec![k],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            b.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);
        if let Some(out) = run_main(&module) {
            assert_eq!(out, "42 99");
        }
    }
}

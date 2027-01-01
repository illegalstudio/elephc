//! Purpose:
//! Orchestrates AST-to-EIR lowering for a complete checked program.
//!
//! Called from:
//! - `crate::ir_lower::lower_program()`.
//!
//! Key details:
//! - Declaration bodies are lowered before synthetic `main`; declaration
//!   statements themselves are no-ops inside `main`.
//! - The module is validated before it is returned to CLI/test callers.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::codegen::platform::Target;
use crate::codegen::RuntimeFeatures;
use crate::intrinsics::IntrinsicCall;
use crate::ir::{
    validate_module, ExternDecl, ExternParamDecl, Function, Immediate, Instruction, IrType,
    LocalKind, Module, Op, TraitMethodInfo,
};
use crate::ir_lower::{builtin_datetime, function, LoweringError};
use crate::names::php_symbol_key;
use crate::parser::ast::{
    ClassMethod, Expr, ExprKind, Program, StaticReceiver, Stmt, StmtKind, Visibility,
};
use crate::types::{CheckResult, ClassInfo, FunctionSig, InterfaceInfo, PhpType};

mod metadata;
mod runtime_features;
mod eval_aot;
mod eval_demand;
/// Read by `reflection` and `builtin_datetime`: which builtin surfaces the module's bridge-run
/// eval fragments can name, so those surfaces are lowered in proportion to the fragments.
pub(in crate::ir_lower) use eval_demand::{eval_demand, instruction_uses_eval};
#[allow(unused_imports)] // matched by the eval demand tests only
pub(in crate::ir_lower) use eval_demand::EvalDemand;
/// Read by `builtin_datetime`, which decides whether a module's eval fragments can reach the
/// date alias surface — a question only the fragment text can answer.
/// Read by `builtin_datetime`, which asks whether a module's eval fragments can reach the date
/// alias surface. `eval_literal_call_requires_bridge` is the authority on that: a fragment the
/// planner can compile ahead of time resolves its names through ordinary lowering, where the
/// reachability fixpoint already sees them; one that still needs the bridge resolves them at
/// runtime and can reach anything, including through an `include`.
pub(crate) use runtime_features::eval_literal_call_requires_bridge;
mod declaration_metadata;
mod function_declarations;
mod class_methods;
mod spl_discovery;
mod spl_metadata;
mod spl_support;
mod spl_lowering;

use metadata::*;
use runtime_features::*;
use eval_aot::*;
use declaration_metadata::*;
use function_declarations::*;
use class_methods::*;
use spl_discovery::*;
use spl_metadata::*;
use spl_support::*;
use spl_lowering::*;

pub(super) use eval_aot::all_lowered_functions;
pub(super) use runtime_features::include_lowered_runtime_features;
#[allow(unused_imports)] // used by the binary's pipeline only
pub(crate) use runtime_features::module_runs_interpreted_code;
pub(super) use function_declarations::{
    close_function_global_names_over_calls, collect_function_global_names,
};
pub(super) use spl_discovery::{
    class_data_name, dynamic_object_new_metadata_names, php_method_key, string_data_name,
};
pub(super) use spl_lowering::class_method_already_lowered;

/// Lowers an optimized typed AST program into a validated EIR module.
///
/// `web` mirrors the CLI `--web` flag (the same source
/// `codegen_ir::block_emit::emit_module` receives) and is stored on the
/// returned module so every lowering entry point in `function.rs` can gate
/// request-superglobal type seeding on it; see `Module::web`.
pub(crate) fn lower(
    program: &Program,
    check_result: &CheckResult,
    target: Target,
    source_path: Option<&Path>,
    web: bool,
) -> Result<Module, LoweringError> {
    crate::compiler_stack::with_compiler_stack(|| {
        let _param_lines = super::expr::install_param_decl_lines(program, &check_result.classes);
        lower_on_compiler_stack(program, check_result, target, source_path, web)
    })
}

/// The lowering body, running on the stack [`lower`] established.
fn lower_on_compiler_stack(
    program: &Program,
    check_result: &CheckResult,
    target: Target,
    source_path: Option<&Path>,
    web: bool,
) -> Result<Module, LoweringError> {
    crate::ir_lower::expr::clear_descendant_cache();
    super::diagnostics::begin_collection();
    // Program globals live in compile-time-named symbols. A runtime `$GLOBALS` key cannot
    // address one, so lowering refuses instead of reading or writing a detached projection.
    if let Some(span) = crate::global_decls::find_dynamic_globals_key(program) {
        return Err(LoweringError::Unsupported(crate::errors::CompileError::new(
            span,
            "Dynamic $GLOBALS keys are not supported; use a literal key",
        )));
    }
    let _closure_param_hints =
        crate::ir_lower::closure_param_hints::install(&check_result.closure_param_hints);
    let _keyed_variadic_closures = crate::ir_lower::keyed_variadic_closures::install(
        &check_result.keyed_variadic_closures,
    );
    let _closure_defaults = crate::ir_lower::initializer_reads::install(check_result);
    // A program that runs dynamic `eval()` code can define constants after schema creation.
    // Declared initializers must ask the eval runtime for those names instead of reading native
    // global storage, which never receives them.
    let mut constants = crate::codegen::collect_constants(program, target);
    let builtin_constants = crate::codegen::collect_constants(&Vec::new(), target);
    let mut declared_constants = HashMap::new();
    crate::types::checker::collect_global_constants(program, &mut declared_constants);
    let runtime_defines: HashSet<String> = check_result
        .native_defined_constants
        .iter()
        .filter(|name| {
            // A `const` built from a run-time `define()` value has a cell of its own.
            (!declared_constants.contains_key(*name)
                || check_result.define_storage.contains_key(*name))
                && !builtin_constants.contains_key(*name)
        })
        .cloned()
        .collect();
    // `define()` evaluates its value once: only a literal value may be evaluated again by a read.
    let inline_defines: HashSet<String> = check_result
        .define_storage
        .iter()
        .filter(|(_, storage)| {
            **storage == crate::types::define_storage::DefineStorage::Inline
        })
        .map(|(name, _)| name.clone())
        .collect();
    constants.retain(|name, _| !runtime_defines.contains(name) || inline_defines.contains(name));
    let _program_eval = crate::ir_lower::program_eval::install(
        check_result.program_contains_eval || crate::ir_lower::body_contains_eval_call(program),
        &check_result.native_defined_constants,
        runtime_defines.clone(),
        inline_defines,
        &check_result.define_types,
    );
    crate::ir_lower::program_eval::set_widened_ref_param_types(&check_result.widened_ref_param_types);
    let mut module = Module::new(target);
    module.program_global_write_names = crate::global_decls::collect_global_write_names(program);
    module.checker_hydrates_objects = check_result.program_names_unserialize;
    module.checker_names_output_observer = check_result.program_names_output_observer;
    module.source_path = source_path.map(crate::source::canonical_source_path);
    // Codegen may run on another thread than parsing, so freeze the span-to-file table here.
    // Paths are canonicalized exactly like `_script_source_file` and `__FILE__`: the CLI may
    // name the entry file through a symlink, and a diagnostic must not report that spelling.
    module.source_paths = crate::span::Span::registered_source_paths()
        .into_iter()
        .map(|(id, path)| (id, crate::source::canonical_source_path(Path::new(&path))))
        .collect();
    module.web = web;
    // A `define()`d constant exists once its call ran, so the inventories read its flag instead.
    module.user_defined_constants = constants
        .keys()
        .filter(|name| !builtin_constants.contains_key(*name) && !runtime_defines.contains(*name))
        .cloned()
        .collect();
    module.user_defined_constants.sort();
    module.runtime_defines = runtime_defines.into_iter().collect();
    module.global_constants = constants.clone();
    let fiber_return_sigs = crate::ir_lower::fibers::collect_fiber_return_sigs(program);
    populate_metadata(&mut module, program, check_result);
    lower_function_declarations(
        program,
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    // A completed source function's refusal is definitive. Avoid lowering the prelude's
    // class catalog when an unsupported native reference already rejects the program.
    super::diagnostics::discharge(&module);
    if let Some(error) = super::diagnostics::take_first() {
        return Err(LoweringError::Unsupported(error));
    }
    lower_class_like_methods(
        program,
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    lower_property_init_thunks(&mut module, check_result, &constants, &fiber_return_sigs);
    function::lower_main(
        program,
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    // Source bodies have finished their speculative lowering and rollback. A definitive
    // refusal cannot be repaired by the synthetic eval/reflection helpers below, so report
    // it before materializing the opaque-eval builtin catalog for a rejected program.
    super::diagnostics::discharge(&module);
    if let Some(error) = super::diagnostics::take_first() {
        return Err(LoweringError::Unsupported(error));
    }
    function::lower_eval_native_default_helpers(
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    lower_literal_eval_aot_functions(&mut module, check_result, &constants, &fiber_return_sigs);
    lower_dynamic_constructor_thunks(&mut module, check_result, &constants, &fiber_return_sigs);
    function::lower_optional_interface_adapters(&mut module);
    function::lower_narrowed_vtable_adapters(&mut module);
    function::lower_destructor_discard_adapters(&mut module);
    function::lower_object_comparison_dispatch(&mut module);
    function::lower_user_wrapper_context_dispatch(&mut module);
    include_lowered_runtime_features(&mut module);
    super::reflection::lower_referenced_builtin_methods(
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    lower_referenced_builtin_spl_methods(&mut module, check_result, &constants, &fiber_return_sigs);
    builtin_datetime::lower_referenced_builtin_datetime_methods(
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    );
    include_lowered_runtime_features(&mut module);
    // Applicators are planned from the LOWERED module: their candidate classes and invocation
    // scopes come from the `RuntimeFnId::CloneWith` sites this program actually contains.
    super::clone_overrides::lower_clone_override_applicators(
        &mut module,
        check_result,
        &constants,
        &fiber_return_sigs,
    )?;
    // Sodium prelude helpers carry cryptographic operands. php-src strips argument values
    // from every frame of an exception raised by ext/sodium. The eight by-reference
    // mutators are public prelude functions, so their helpers stay hidden to avoid a
    // duplicate frame; every registry builtin has no public AST function, so its helper
    // publishes the public `sodium_*` name for the internal-function frame php-src prints.
    const SODIUM_MUTATORS: &[&str] = &[
        "sodium_add",
        "sodium_increment",
        "sodium_memzero",
        "sodium_crypto_generichash_update",
        "sodium_crypto_generichash_final",
        "sodium_crypto_secretstream_xchacha20poly1305_push",
        "sodium_crypto_secretstream_xchacha20poly1305_pull",
        "sodium_crypto_secretstream_xchacha20poly1305_rekey",
    ];
    for function in &mut module.functions {
        if let Some(suffix) = function.name.strip_prefix("__elephc_sodium_") {
            let public = format!("sodium_{suffix}");
            let is_builtin = elephc_builtin_contract::SODIUM_FUNCTIONS
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&public));
            let is_mutator = SODIUM_MUTATORS
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&public));
            function.source_name = (is_builtin && !is_mutator).then_some(public);
            function.flags.is_synthetic = true;
        }
    }
    super::boxed_operators::lower_requested(&mut module);
    super::string_bitwise::lower_requested(&mut module);
    include_lowered_runtime_features(&mut module);
    super::boxed_array_appends::normalize_module(&mut module);
    super::closure_scopes::specialize_module(&mut module);
    // The resolvers bind the callback in the scope of each `assert()` caller, closures rebound
    // to a class included, and lower `is_callable()` and the callable builders they need.
    include_lowered_runtime_features(&mut module);
    super::assert_resolvers::lower(&mut module, check_result, &constants, &fiber_return_sigs);
    include_lowered_runtime_features(&mut module);
    super::effect_refinement::refine_module(&mut module);
    reserve_eval_subclass_property_storage(&mut module);
    // A refused shape is reported before validation: the placeholder EIR those sites emit
    // keeps the module well formed, but the program must not reach codegen regardless.
    super::diagnostics::discharge(&module);
    if let Some(error) = super::diagnostics::take_first() {
        return Err(LoweringError::Unsupported(error));
    }
    module.erase_declared_callable_types();
    super::reference_property_validators::add_union_reference_coercers(&mut module);
    validate_module(&module).map_err(|error| super::validation_context::describe(&module, error))?;
    // `[&$p->n]` and `unserialize()` both share a typed property's cell with an array entry, so
    // any strict file needs the writing instruction's mode published.
    let has_strict_code = module
        .function_bodies()
        .any(|function| function.instructions.iter().any(|inst| inst.strict_types));
    module.publishes_strict_array_stores = has_strict_code;
    Ok(module)
}

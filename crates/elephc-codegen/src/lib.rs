#![cfg_attr(test, allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case))]
//! Purpose:
//! Canonical EIR-consuming assembly backend and public codegen facade.
//! Lowers an EIR `Module` to target assembly while re-exporting shared ABI/runtime helpers.
//!
//! Called from:
//! - `crate::pipeline::compile()` after AST-to-EIR lowering and IR optimization.
//!
//! Key details:
//! - EIR is the compiler's codegen contract for emitted user assembly.
//! - `crate::codegen_support` owns shared target, runtime, ABI, and metadata helpers.
pub use elephc_abi::abi;
pub use elephc_abi::emit;

pub mod block_emit;
pub mod block_layout;
pub use block_emit::generic_body_sharing_oracle;
pub use elephc_ir::callable_reachability;
pub mod callable_signatures;
pub mod const_default_values;
pub mod constant_materialization;
pub mod context;
pub mod enum_singletons;
pub mod eval_callable_helpers;
pub mod eval_class_constant_helpers;
pub mod eval_argument_helpers;
pub mod eval_constructor_helpers;
pub mod eval_error_handler_helpers;
pub mod eval_handler_helpers;
pub mod eval_inventory_helper;
pub mod eval_method_helpers;
pub mod eval_value_helpers;
pub mod eval_property_helpers;
pub mod eval_ref_arg_helpers;
pub mod eval_reflection_helpers;
pub mod eval_reflection_mirrors;
pub mod eval_reflection_owner_helpers;
pub mod eval_static_property_helpers;
pub mod eval_status_helper;
pub mod fibers;
pub mod frame;
pub mod function_variants;
pub mod literal_defaults;
pub mod literal_method_index;
pub mod local_analysis;
pub use local_analysis::ReferenceArgumentStorage;
pub mod mbstring_configuration;
pub mod null_local_proof;
pub mod lower_inst;
pub mod lower_term;
pub mod machine_peephole;
pub mod parallel_moves;
pub mod runtime_callable_invoker;
#[cfg(test)]
pub use runtime_callable_invoker::function_returns_owned_string;
pub mod rotated_loops;
pub mod runtime_metadata;
pub mod return_ownership;
pub mod shared_count_guard;
pub mod shared_property_read;
pub mod shared_literal_property_read;
pub mod shared_literal_property_write;
pub mod shared_helper;
pub mod shared_mixed_string;
pub mod shared_mbstring_callable;
pub mod shared_state;
pub mod stack_guard;
pub use elephc_ir_passes::stack_numeric;
pub mod value_placement;
pub mod web;
use runtime_metadata::*;

pub use elephc_codegen_support::platform;
pub use elephc_codegen_support::sentinels::{set_null_repr, NullRepr};
pub use elephc_codegen_support::sentinels::{
    NULL_SENTINEL, UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
};
pub use elephc_codegen_support::bcmath;
pub use elephc_codegen_support::callable_descriptor;
pub use elephc_codegen_support::callable_dispatch;
pub use elephc_codegen_support::callable_invoker_args;
pub use elephc_codegen_support::cdylib;
pub use elephc_codegen_support::curl;
pub use elephc_core::data_section;
pub use elephc_codegen_support::hash_crypto;
pub use elephc_codegen_support::iconv_bridge;
pub use elephc_codegen_support::interface_wrappers;
pub use elephc_codegen_support::phar_stream;
pub use elephc_codegen_support::random;
pub use elephc_codegen_support::reflection;
pub use elephc_codegen_support::runtime;
pub use elephc_codegen_support::sentinels;
pub use elephc_codegen_support::stream_filters;
pub use elephc_codegen_support::tls;
pub use elephc_codegen_support::visibility;
pub use elephc_core::compilation_context::autoload_rule_count;
pub use elephc_core::compile_context::compile_php_version;
pub use elephc_codegen_support::declaration_order::declared_class_names;
pub use elephc_codegen_support::declaration_order::declared_interface_names;
pub use elephc_codegen_support::declaration_order::declared_trait_names;
pub use elephc_core::compilation_context::linked_extensions;
pub use elephc_core::compilation_context::linked_stream_readers;
pub use elephc_codegen_support::emit_array_value_type_stamp;
pub use elephc_codegen_support::value_boxing::emit_box_current_owned_value_as_mixed;
pub use elephc_codegen_support::value_boxing::emit_box_current_value_as_mixed;
pub use elephc_codegen_support::value_boxing::emit_box_runtime_payload_as_mixed;
pub use elephc_codegen_support::wrappers::emit_callback_wrapper;
pub use elephc_codegen_support::wrappers::emit_extern_callback_trampoline;
pub use elephc_codegen_support::wrappers::emit_fiber_wrapper;
pub use elephc_codegen_support::value_boxing::emit_release_pushed_refcounted_temp_after_array_push;
pub use elephc_codegen_support::driver_support::emit_write_current_string_stderr;
pub use elephc_codegen_support::driver_support::emit_write_literal_stderr;
pub use elephc_codegen_support::value_boxing::runtime_value_tag;
pub use elephc_codegen_support::value_boxing::container_value_tag;
pub use elephc_codegen_support::value_boxing::REFERENCE_CELL_VALUE_TAG;
#[allow(unused_imports)]
pub use elephc_codegen_support::driver_support::generate_runtime;
pub use elephc_codegen_support::driver_support::generate_runtime_with_features;
pub use elephc_codegen_support::driver_support::generate_runtime_with_features_mode;
pub use elephc_codegen_support::driver_support::generate_runtime_with_features_pic;
pub use elephc_codegen_support::runtime_features::link_requirements_for_runtime_features;
pub use elephc_codegen_support::runtime_features::runtime_features_for_program_and_classes;
pub use elephc_codegen_support::runtime_features::LinkRequirement;
pub use elephc_codegen_support::runtime_features::RuntimeFeatures;
pub use elephc_codegen_support::declaration_order::prepare_declared_name_order;
pub use elephc_core::compilation_context::set_autoload_rule_count;
pub use elephc_core::compilation_context::set_compile_profile;
pub use elephc_core::compilation_context::set_compile_target;
pub use elephc_core::compilation_context::set_ini_overrides;
pub use elephc_core::compilation_context::set_linked_extensions;
pub use elephc_core::compilation_context::set_linked_stream_readers;
pub use elephc_core::compilation_context::set_opcache_api_restricted;
pub use elephc_core::compilation_context::set_opcache_manifest_len;
pub use elephc_core::compilation_context::LinkedStreamReaders;

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use crate::data_section::DataSection;
use crate::emit::Emitter;
use crate::platform::Arch;
use elephc_codegen_support::exports::ExportedFunction;
use elephc_ir::Module;
use elephc_types::PhpType;

/// Which PHP functions carry `--instrument` hooks.
///
/// Instrumenting everything is exact but costs two clock reads and a bookkeeping
/// update on every call, which is why it is a dev-build tool. Instrumenting a
/// chosen few keeps that exactness where it was asked for and leaves the rest of
/// the program at full speed — the shape production tracers use.
///
/// The trade is real and is reported rather than hidden: with a partial set, an
/// uninstrumented callee's time lands in its instrumented caller's SELF, so self
/// values stop partitioning the root's inclusive. The runtime is told, and says so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Instrumentation {
    /// No hooks at all.
    #[default]
    Off,
    /// The `{main}` root and every non-synthetic PHP function.
    All,
    /// Only the named functions. `{main}` selects the top-level root; a trailing
    /// `*` matches by prefix, so `PDOStatement::*` covers a class.
    Only(Vec<String>),
}

impl Instrumentation {
    /// Whether any hook is emitted at all.
    pub fn is_on(&self) -> bool {
        !matches!(self, Instrumentation::Off)
    }

    /// Whether this function should carry hooks.
    pub fn covers(&self, name: &str) -> bool {
        match self {
            Instrumentation::Off => false,
            Instrumentation::All => true,
            Instrumentation::Only(names) => names.iter().any(|pattern| {
                match pattern.strip_suffix('*') {
                    Some(prefix) => name.starts_with(prefix),
                    None => name == pattern,
                }
            }),
        }
    }

    /// Whether the set is a subset, which is what makes the numbers need a caveat.
    pub fn is_partial(&self) -> bool {
        matches!(self, Instrumentation::Only(_))
    }
}



/// Output artifact kind selected by the compiler's `--emit` flag.
///
/// `Executable` produces a standalone native binary with a process entry point.
/// `Cdylib` produces a position-independent shared library with exported lifecycle hooks.
/// `Staticlib` produces an `ar` archive of the same exported surface, for a host
/// that links elephc into its own binary — an Xcode project, say — instead of
/// loading it at run time.
///
/// `Staticlib` is *not* PIC. `Emitter::new_pic` exists for dynamic loading,
/// where the loader must resolve cross-object references at `dlopen` time; its
/// GOT indirection is unrelated to position independence as such. An archive is
/// merged once into the host's final binary by the host's own linker, exactly
/// like the executable path, whose non-PIC output is already PC-relative and
pub use elephc_core::emit::Emit;

/// Compile-time process-isolation model selected for a `--web` executable.
///
/// This value is consumed while emitting the process-entry symbol, so the
/// entry stub references only the requested server entry and does not branch
/// on the isolation model while serving requests.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum WebIsolation {
    /// Run PHP synchronously inside each prefork worker, matching the original server.
    #[default]
    Worker,
    /// Dispatch requests to a persistent supervised pool of handler processes.
    Pool,
    /// Fork one disposable handler process for every request.
    Request,
}

impl WebIsolation {
    /// Returns the bridge C symbol embedded in the generated process-entry stub.
    pub const fn bridge_symbol(self) -> &'static str {
        match self {
            Self::Worker => "elephc_web_run",
            Self::Pool => "elephc_web_run_pool",
            Self::Request => "elephc_web_run_request",
        }
    }
}

/// Error returned by the Phase 04 IR backend while a required lowering path is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenIrError {
    message: String,
}

impl CodegenIrError {
    /// Creates an error for an EIR shape that is malformed or missing required metadata.
    pub fn invalid_module(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Creates an error for an EIR opcode or backend option not lowered in Phase 04 yet.
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self {
            message: format!("unsupported EIR backend feature: {}", message.into()),
        }
    }

    /// Creates an error for a missing function-local table entry.
    pub fn missing_entry(kind: &str, raw: u32) -> Self {
        Self {
            message: format!("EIR backend missing {} with id {}", kind, raw),
        }
    }
}

impl fmt::Display for CodegenIrError {
    /// Formats the backend error for CLI diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for CodegenIrError {}

/// Result type returned by IR backend entry points.
pub type Result<T> = std::result::Result<T, CodegenIrError>;

/// Generates user-code assembly from a lowered EIR module.
///
/// The Phase 04 backend currently supports straight-line scalar main programs and
/// returns explicit unsupported-feature errors for paths that are not lowered yet.
#[allow(dead_code)]
pub fn generate_user_asm_from_ir(
    module: &Module,
    gc_stats: bool,
    heap_debug: bool,
) -> Result<String> {
    let exported_functions: HashMap<String, ExportedFunction> = HashMap::new();
    generate_user_asm_from_ir_with_options(
        module,
        gc_stats,
        false, // counters
        Instrumentation::Off, // instrument
        false, // probe
        heap_debug,
        false,
        Emit::Executable,
        &exported_functions,
        true,
        false,
        WebIsolation::Worker,
    )
}

/// Generates user-code assembly from EIR using the same artifact options as the CLI pipeline.
///
/// `regalloc_linear` selects the linear-scan register allocator; when false the
/// backend keeps every value on the stack (the `--regalloc=stack` fallback).
///
/// `web` restructures the process entry for `--web`: the top-level body becomes
/// the C-callable `_elephc_web_handler` and the real entry point becomes a thin
/// stub that calls the bridge symbol selected by `web_isolation`. When false
/// the entry is byte-for-byte the normal exit-based main.
#[allow(clippy::too_many_arguments)]
pub fn generate_user_asm_from_ir_with_options(
    module: &Module,
    gc_stats: bool,
    counters: bool,
    instrument: Instrumentation,
    probe: bool,
    heap_debug: bool,
    requires_elephc_tls: bool,
    emit: Emit,
    exported_functions: &HashMap<String, ExportedFunction>,
    regalloc_linear: bool,
    web: bool,
    web_isolation: WebIsolation,
) -> Result<String> {
    generate_user_asm_from_ir_with_options_and_features(
        module,
        gc_stats,
        counters,
        instrument,
        probe,
        heap_debug,
        requires_elephc_tls,
        emit,
        exported_functions,
        regalloc_linear,
        web,
        web_isolation,
    )
    .map(|output| output.asm)
}

/// User assembly together with runtime dependencies introduced by synthetic codegen wrappers.
pub struct GeneratedUserAsm {
    /// Complete target assembly for the user object.
    pub asm: String,
    /// Whether generated wrappers reference native error or exception handler state.
    pub handler_state: bool,
    /// Whether generated wrappers reference the native boxed object clone adapter.
    pub object_clone: bool,
    /// Whether generated wrappers reference the `addcslashes()` runtime helper.
    pub addcslashes: bool,
}

/// Generates user assembly while preserving dependencies discovered after module EIR lowering.
#[allow(clippy::too_many_arguments)]
pub fn generate_user_asm_from_ir_with_options_and_features(
    module: &Module,
    gc_stats: bool,
    counters: bool,
    instrument: Instrumentation,
    probe: bool,
    heap_debug: bool,
    requires_elephc_tls: bool,
    emit: Emit,
    exported_functions: &HashMap<String, ExportedFunction>,
    regalloc_linear: bool,
    web: bool,
    web_isolation: WebIsolation,
) -> Result<GeneratedUserAsm> {
    // Function emission and the metadata tables ask for the referenced-class set many times;
    // it depends only on `module`, so it is computed once for the whole generation.
    let _class_names = ClassNameScope::enter(module);
    let mut emitter = match emit {
        Emit::Cdylib | Emit::Phpext => Emitter::new_cdylib(module.target),
        // A staticlib joins the executable path: it is linked once into the host
        // binary, so it needs no GOT indirection, but it still exposes the same
        // recoverable host boundary as a cdylib.
        Emit::Staticlib => Emitter::new_staticlib(module.target),
        Emit::Executable => Emitter::new(module.target),
    };
    // User bodies can contain host-boundary notifications in addition to the separately
    // generated runtime object, so they need the output profile before EIR lowering begins.
    emitter.phpext_output = emit == Emit::Phpext;
    if module.target.arch == Arch::X86_64 {
        emitter.emit_text_prelude();
    }
    let mut data = DataSection::new();
    let shared = block_emit::emit_module(
        module,
        &mut emitter,
        &mut data,
        gc_stats,
        counters,
        instrument,
        probe,
        heap_debug,
        requires_elephc_tls,
        emit,
        regalloc_linear,
        web,
        web_isolation,
    )?;
    finalize_user_asm(
        module,
        emitter,
        data,
        emit,
        exported_functions,
        heap_debug,
        shared,
        regalloc_linear,
    )
}

/// Appends literal data and the minimal user-runtime metadata needed by linked helpers.
fn finalize_user_asm(
    module: &Module,
    mut emitter: Emitter,
    mut data: DataSection,
    emit: Emit,
    exported_functions: &HashMap<String, ExportedFunction>,
    heap_debug: bool,
    mut shared: shared_state::SharedCodegenState,
    regalloc_linear: bool,
) -> Result<GeneratedUserAsm> {
    let eval_bridge = module.required_runtime_features.eval_bridge;
    mbstring_configuration::emit(module, &mut emitter, &mut data);
    let emit_eval_reflection_metadata =
        eval_bridge || module.required_runtime_features.eval_scope;
    if eval_bridge {
        eval_property_helpers::emit_eval_property_helpers(module, &mut emitter, &mut data);
        eval_static_property_helpers::emit_eval_static_property_helpers(
            module,
            &mut emitter,
            &mut data,
        );
        eval_class_constant_helpers::emit_eval_class_constant_helpers(
            module,
            &mut emitter,
            &mut data,
        );
        // The catalog is registered by ONE module-level helper, and it is emitted
        // BEFORE the callable-argument-normalizer gate below, not after it:
        // registering a native free function can REQUIRE that normalizer
        // (`emit_eval_native_function_invoker_inline` raises
        // `shared.callable_argument_normalizer`), and that gate is the flag's
        // only reader. Emitting it afterwards would leave the flag unread and
        // the program would call a normalizer that was never emitted.
        eval_inventory_helper::emit_eval_inventory_helper(
            module,
            &mut emitter,
            &mut data,
            &mut shared,
            regalloc_linear,
        )?;
    }
    let eval_callable_support_needed =
        eval_bridge && eval_callable_helpers::module_needs_eval_callable_descriptor_support(module);
    let eval_callable_support = eval_callable_helpers::emit_eval_callable_descriptor_support(
        module,
        &mut emitter,
        &mut data,
        eval_callable_support_needed,
    );
    if eval_bridge {
        eval_error_handler_helpers::emit_eval_error_handler_helpers(
            module,
            &mut emitter,
            &eval_callable_support,
        );
        eval_handler_helpers::emit_eval_exception_handler_helpers(
            module,
            &mut emitter,
            &eval_callable_support,
        );
        eval_constructor_helpers::emit_eval_constructor_helpers(
            module,
            &mut emitter,
            &mut data,
            &eval_callable_support,
        );
        eval_method_helpers::emit_eval_method_helpers(
            module,
            &mut emitter,
            &mut data,
            &eval_callable_support,
        );
        eval_reflection_helpers::emit_eval_reflection_helpers(module, &mut emitter);
        eval_reflection_owner_helpers::emit_eval_reflection_owner_helpers(module, &mut emitter);
    }
    // Shared boxed-callable selectors the bodies requested, and the argument normalizer.
    // Emitting either can reach a builtin wrapper that requests another selector or raises
    // the normalizer flag, so both are drained until neither makes progress.
    let mut normalizer_emitted = false;
    loop {
        let mut progressed = lower_inst::callables::emit_pending_callable_selectors(
            module,
            &mut emitter,
            &mut data,
            &mut shared,
        )?;
        if !normalizer_emitted
            && (shared.callable_argument_normalizer || eval_callable_support.argument_normalizer_needed)
        {
            lower_inst::emit_callable_argument_normalizer(module, &mut emitter, &mut data, &mut shared)?;
            normalizer_emitted = true;
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    // The eval status dispatch is the same at every call site, so it is one
    // module-level helper too. Emitted OUTSIDE the bridge gate: a literal-eval
    // program uses the eval SCOPE accessors without linking the bridge, and
    // those report statuses through the same helper.
    eval_status_helper::emit_eval_status_helper(
        module,
        &mut emitter,
        &mut data,
        &mut shared,
        regalloc_linear,
    )?;
    let empty_globals = HashSet::<String>::new();
    let empty_static_vars = HashMap::<(String, String), PhpType>::new();
    let user_functions = runtime_user_function_sigs(module);
    let function_variant_groups = runtime_function_variant_groups(module);
    let mut allowed_class_names = runtime_referenced_class_names(module);
    if module_uses_dynamic_callable_lookup(module)
        || module_uses_unserialize(module)
        || module.required_runtime_features.eval_bridge
    {
        allowed_class_names.extend(module.class_infos.keys().cloned());
    }
    let runtime_interfaces = runtime_referenced_interfaces(module, &allowed_class_names);
    let runtime_classes = runtime_class_infos(module);
    // Source adapters are emitted for EVERY class whose method body is emitted (the
    // `runtime_classes` trim keeps exactly those), not only for the runtime-referenced
    // classes: a direct call site (`emit_direct_resolved_method_call`, the callback
    // targets, the shared Mixed ladders) names the adapter of any class with an emitted
    // body, and the vtable tables merely add more references to the same symbols.
    elephc_codegen_support::source_method_adapters::emit_source_method_adapters(
        &mut emitter,
        &runtime_classes,
        None,
    )
    .map_err(CodegenIrError::invalid_module)?;
    crate::interface_wrappers::emit_interface_return_wrappers(
        &mut emitter,
        &runtime_interfaces,
        &runtime_classes,
        Some(&allowed_class_names),
    )
    .map_err(CodegenIrError::invalid_module)?;
    emit_intrinsic_method_wrappers(module, &mut emitter);
    if emit.is_library() {
        let mut sorted_exports: Vec<&ExportedFunction> = exported_functions.values().collect();
        sorted_exports.sort_by(|a, b| a.c_name.cmp(&b.c_name));
        let startup = module.mbstring_startup.as_ref().map(|_| "__rt_mbstring_startup_status");
        if emit == Emit::Phpext {
            crate::cdylib::emit_phpext_exports(
                &mut emitter,
                &mut data,
                module.target,
                &sorted_exports,
                heap_debug,
                startup,
            );
        } else {
            // `--with-apm`: the library counts its export calls.
            let apm = shared.apm_only.then_some(crate::cdylib::LibraryApm {
                collector: shared.apm_collector,
                rules: shared.apm_rules,
            });
            crate::cdylib::emit_cdylib_exports(
                &mut emitter,
                &mut data,
                module.target,
                &sorted_exports,
                heap_debug,
                startup,
                apm,
            );
        }
    }
    let property_initializer_ids = module.functions.iter()
        .filter(|function| function.flags.is_synthetic)
        .filter_map(|function| function.name.strip_prefix("_class_propinit_")?.parse::<u64>().ok())
        .collect();
    let user_data = runtime::emit_runtime_data_user(
        &empty_globals,
        &empty_static_vars,
        &user_functions,
        &function_variant_groups,
        &runtime_interfaces,
        &module.declared_interface_names,
        &module.trait_table.names,
        &module.declared_trait_uses,
        &module.declared_trait_source_lines,
        &runtime_classes,
        &module.enum_infos,
        &property_initializer_ids,
        Some(&allowed_class_names),
        emit_eval_reflection_metadata,
        // The source path now feeds `Throwable::getFile()` and the ` in <file>:<line>`
        // suffix of the uncaught-exception report as well as the eval Reflection
        // source-location hooks, so it is passed unconditionally. It is not new
        // information in the artifact: `__FILE__` already bakes this exact
        // canonicalized string into any program that mentions it, and reference PHP
        // prints it in every fatal error.
        module.source_path.as_deref(),
        module.target,
    )
    .map_err(CodegenIrError::invalid_module)?;

    let data_output = data.emit(module.target);
    let mut user_asm = emitter.output();
    if !data_output.is_empty() {
        user_asm.push('\n');
        user_asm.push_str(&data_output);
    }
    user_asm.push('\n');
    user_asm.push_str(&user_data);
    user_asm.push_str(&emit_native_reference_metadata(module)?);
    let mut exported: HashSet<String> = exported_functions
        .values()
        .map(|export| module.target.extern_symbol(&export.c_name))
        .collect();
    match emit {
        Emit::Cdylib | Emit::Staticlib | Emit::Phpext => {
            for lifecycle in [
                "elephc_abi_version",
                "elephc_init",
                "elephc_shutdown",
                "elephc_last_status",
                "elephc_last_error",
                "elephc_free",
            ] {
                exported.insert(module.target.extern_symbol(lifecycle));
            }
        }
        // An executable exports only its entry point. Everything else is `.globl` purely so the
        // two objects can find each other, and a `.globl` is an export — hence a dead-strip root,
        // which is why unreferenced per-class machinery survived stripping.
        Emit::Executable => {
            exported.insert(module.target.extern_symbol("main"));
        }
    }
    // The GCC driver contributes the ELF CRT `_init`/`_fini` definitions after
    // assembly. Hidden undefined declarations here propagate local visibility
    // to those definitions in the final shared object.
    let additional_internal: &[&str] = if matches!(emit, Emit::Cdylib)
        && module.target.platform == platform::Platform::Linux
    {
        &["_init", "_fini"]
    } else {
        &[]
    };
    let generated_runtime_features = shared.generated_runtime_features();
    Ok(GeneratedUserAsm {
        asm: crate::visibility::append_hidden_directives_with_extras(
            user_asm,
            &exported,
            module.target.platform,
            additional_internal,
        ),
        handler_state: generated_runtime_features.handler_state,
        object_clone: generated_runtime_features.object_clone,
        addcslashes: generated_runtime_features.addcslashes,
    })
}

#[cfg(test)]
mod instrumentation_tests {
    use super::Instrumentation;

    /// Selection decides who pays the per-call cost, so a pattern matching too much
    /// silently reinstates the overhead the flag exists to avoid — and one matching
    /// too little leaves a hole in the profile with nothing to show for it.
    #[test]
    fn selection_matches_exactly_or_by_prefix() {
        let only = Instrumentation::Only(vec![
            "process_order".to_string(),
            "PDOStatement::*".to_string(),
        ]);
        assert!(only.covers("process_order"));
        assert!(only.covers("PDOStatement::execute"));
        assert!(only.covers("PDOStatement::"), "the bare prefix still matches");
        // A name that merely CONTAINS a pattern is not a match: substring matching
        // would sweep in unrelated functions and quietly restore the full cost.
        assert!(!only.covers("run_process_order"));
        assert!(!only.covers("PDO::execute"));
        assert!(!only.covers("format_money"));

        let main_only = Instrumentation::Only(vec!["{main}".to_string()]);
        assert!(main_only.covers("{main}"));
        assert!(!main_only.covers("main"), "the display-root spelling is explicit");

        assert!(Instrumentation::All.covers("anything"));
        assert!(!Instrumentation::Off.covers("anything"));
    }

    /// Only a subset changes what "self" means, so only a subset carries the caveat.
    #[test]
    fn partiality_is_what_triggers_the_caveat() {
        assert!(!Instrumentation::Off.is_partial());
        assert!(
            !Instrumentation::All.is_partial(),
            "full coverage needs no caveat"
        );
        assert!(Instrumentation::Only(vec!["a".to_string()]).is_partial());

        assert!(!Instrumentation::Off.is_on());
        assert!(Instrumentation::All.is_on());
        assert!(Instrumentation::Only(vec!["a".to_string()]).is_on());
    }
}

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    use elephc_core::hooks;
    hooks::install_prelude_hooks::set(|| ());
    hooks::builtin_callable_takes_callback_params::set(|_| false);
    hooks::strict_php_hidden_builtin_for_profile::set(elephc_builtins::checker_builtins::catalog::strict_php_hidden_builtin_for_profile);
    hooks::strict_php_hidden_builtin::set(elephc_builtins::checker_builtins::catalog::strict_php_hidden_builtin);
    hooks::compiler_only_builtin::set(elephc_builtins::checker_builtins::catalog::compiler_only_builtin);
    hooks::is_php_visible_builtin_function_for_profile::set(|_, _| true);
    hooks::is_php_visible_builtin_function_for_target::set(|_, _, _| true);
    hooks::builtin_registry_lookup_exists::set(|name| elephc_builtins::registry::lookup(name).is_some());
    hooks::builtin_registry_function_sig::set(elephc_builtins::registry::function_sig);
    hooks::builtin_registry_first_class_callable_sig::set(elephc_builtins::registry::first_class_callable_sig);
    hooks::canonical_builtin_function_name::set(elephc_builtins::checker_builtins::canonical_builtin_function_name);
    hooks::builtin_function_sig::set(elephc_builtins::registry::function_sig);
    hooks::builtin_lookup_or_callback_param::set(|_| false);
    hooks::builtin_result_is_proven_independent::set(|_| false);
    hooks::fold_constant_expression::set(|e| e);
    hooks::fold_stmt::set(|s| s);
    hooks::fold_block::set(|stmts| stmts);
    hooks::fold_callable_body::set(|body, _| body);
    hooks::float_key_is_silent::set(|_| false);
    hooks::timezone_version_string::set(String::new);
    hooks::active_fold_target::set(|| None);
    hooks::active_fold_user_function_exists::set(|_| false);
    hooks::active_target_guard_condition::set(|| false);
    hooks::namespace_fallback_resolve_call::set(|_, _, _| None);
    hooks::namespace_fallback_resolve_name::set(|n| n);
    hooks::strict_php_is_enabled::set(|| false);
    elephc_codegen_support::runtime_hooks::eval_runtime_bridge_libraries::set(elephc_builtins::registry::eval_runtime_bridge_libraries);
    hooks::parse_literal_fragment::set(elephc_resolver::eval_aot::parse_literal_fragment);
}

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

mod block_emit;
mod block_layout;
pub use block_emit::generic_body_sharing_oracle;
pub(crate) mod callable_reachability;
mod callable_signatures;
mod const_default_values;
mod constant_materialization;
pub(crate) mod context;
mod enum_singletons;
mod eval_callable_helpers;
mod eval_class_constant_helpers;
mod eval_argument_helpers;
mod eval_constructor_helpers;
mod eval_error_handler_helpers;
mod eval_handler_helpers;
mod eval_inventory_helper;
mod eval_method_helpers;
mod eval_value_helpers;
mod eval_property_helpers;
mod eval_ref_arg_helpers;
mod eval_reflection_helpers;
mod eval_reflection_mirrors;
mod eval_reflection_owner_helpers;
mod eval_static_property_helpers;
mod eval_status_helper;
mod fibers;
mod frame;
mod function_variants;
mod literal_defaults;
mod literal_method_index;
mod local_analysis;
pub(crate) use local_analysis::ReferenceArgumentStorage;
mod mbstring_configuration;
mod null_local_proof;
pub(crate) mod lower_inst;
mod lower_term;
mod machine_peephole;
mod parallel_moves;
mod runtime_callable_invoker;
pub(crate) use runtime_callable_invoker::reference_return::emit_boxed_reference_return;
#[cfg(test)]
pub(crate) use runtime_callable_invoker::function_returns_owned_string;
mod rotated_loops;
mod runtime_metadata;
mod return_ownership;
mod shared_count_guard;
mod shared_property_read;
mod shared_literal_property_read;
mod shared_literal_property_write;
mod shared_helper;
mod shared_mixed_string;
mod shared_mbstring_callable;
mod shared_state;
pub(crate) mod stack_guard;
pub(crate) mod stack_numeric;
pub mod value_placement;
mod web;
use runtime_metadata::*;

pub(crate) use crate::codegen_support::collect_constants;
pub use crate::codegen_support::platform;
pub use crate::codegen_support::sentinels::{set_null_repr, NullRepr};
pub(crate) use crate::codegen_support::sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
pub(crate) use crate::codegen_support::{
    abi, bcmath, callable_descriptor, callable_dispatch, callable_invoker_args, cdylib,
    curl, data_section, emit, hash_crypto, iconv_bridge, interface_wrappers, phar_stream,
    random, reflection, runtime,
    sentinels, stream_filters,
    tls, visibility,
};
pub(crate) use crate::codegen_support::{
    autoload_rule_count, compile_php_version, declared_class_names,
    declared_interface_names, declared_trait_names, linked_extensions, linked_stream_readers,
    emit_array_value_type_stamp, emit_box_current_owned_value_as_mixed,
    emit_box_current_value_as_mixed, emit_box_runtime_payload_as_mixed, emit_callback_wrapper,
    emit_extern_callback_trampoline, emit_fiber_wrapper,
    emit_release_pushed_refcounted_temp_after_array_push, emit_write_current_string_stderr,
    emit_write_literal_stderr, runtime_value_tag, container_value_tag,
};
#[allow(unused_imports)]
pub use crate::codegen_support::{
    generate_runtime, generate_runtime_with_features, generate_runtime_with_features_mode,
    generate_runtime_with_features_pic, link_requirements_for_runtime_features,
    runtime_features_for_program_and_classes, LinkRequirement, RuntimeFeatures,
};
pub use crate::codegen_support::{
    prepare_declared_name_order, set_autoload_rule_count, set_compile_profile,
    set_compile_target, set_ini_overrides, set_linked_extensions, set_linked_stream_readers,
    set_opcache_api_restricted, set_opcache_manifest_len, LinkedStreamReaders,
};

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::exports::ExportedFunction;
use crate::ir::Module;
use crate::types::PhpType;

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
/// already yields PIE binaries.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Emit {
    Executable,
    Cdylib,
    Staticlib,
    /// A real PHP module with host-owned Zend registration and request snapshots.
    Phpext,
}

impl Emit {
    /// Returns whether this artifact is a library exposing `#[Export]`
    /// trampolines and lifecycle symbols rather than a process entry point.
    pub fn is_library(self) -> bool {
        matches!(self, Emit::Cdylib | Emit::Staticlib | Emit::Phpext)
    }
}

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
    pub(crate) const fn bridge_symbol(self) -> &'static str {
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
    pub(super) fn invalid_module(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Creates an error for an EIR opcode or backend option not lowered in Phase 04 yet.
    pub(super) fn unsupported(message: impl Into<String>) -> Self {
        Self {
            message: format!("unsupported EIR backend feature: {}", message.into()),
        }
    }

    /// Creates an error for a missing function-local table entry.
    pub(super) fn missing_entry(kind: &str, raw: u32) -> Self {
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
        true, // emit_source_markers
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
    emit_source_markers: bool,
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
        emit_source_markers,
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
    /// Whether generated wrappers box a `popen()` pipe resource.
    pub popen_resource: bool,
    /// Whether generated wrappers box an `opendir()`/`dir()` directory resource.
    pub directory_resource: bool,
    /// Whether generated wrappers return an owned process resource.
    pub process_resource: bool,
}

impl GeneratedUserAsm {
    /// Adds the runtime families the generated wrappers need to `features`, the module's own.
    ///
    /// The runtime object is built from the result, so every caller that links this assembly
    /// (the pipeline and the test harness) merges through here rather than field by field.
    pub fn add_runtime_features(&self, features: &mut crate::codegen_support::RuntimeFeatures) {
        features.handler_state |= self.handler_state;
        features.object_clone |= self.object_clone;
        features.addcslashes |= self.addcslashes;
        features.popen_resource |= self.popen_resource;
        features.directory_resource |= self.directory_resource;
        features.process_resource |= self.process_resource;
    }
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
    emit_source_markers: bool,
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
    emitter.source_markers = emit_source_markers;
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
    crate::codegen_support::source_method_adapters::emit_source_method_adapters(
        &mut emitter,
        &runtime_classes,
        None,
    )
    .map_err(CodegenIrError::invalid_module)?;
    crate::codegen::interface_wrappers::emit_interface_return_wrappers(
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
            crate::codegen::cdylib::emit_phpext_exports(
                &mut emitter,
                &mut data,
                module.target,
                &sorted_exports,
                heap_debug,
                startup,
            );
        } else {
            // `--with-apm`: the library counts its export calls.
            let apm = shared.apm_only.then_some(crate::codegen::cdylib::LibraryApm {
                collector: shared.apm_collector,
                rules: shared.apm_rules,
            });
            crate::codegen::cdylib::emit_cdylib_exports(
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
    lower_inst::builtins::arrays::emit_range_size_message_helper(
        module, &mut emitter, &mut data, &mut shared, regalloc_linear,
    )?;
    let property_initializer_ids = module.functions.iter()
        .filter(|function| function.flags.is_synthetic)
        .filter_map(|function| function.name.strip_prefix("_class_propinit_")?.parse::<u64>().ok())
        .collect();
    let mut user_data = runtime::emit_runtime_data_user(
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

    elephc_memoir::cleanup_fast_paths::program::append_policy(
        &mut user_data,
        emit == Emit::Executable && shared.module_runtime_facts(module).cleanup_cannot_call_php,
    );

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
        asm: crate::codegen::visibility::append_hidden_directives_with_extras(
            user_asm,
            &exported,
            module.target.platform,
            additional_internal,
        ),
        handler_state: generated_runtime_features.handler_state,
        object_clone: generated_runtime_features.object_clone,
        addcslashes: generated_runtime_features.addcslashes,
        popen_resource: generated_runtime_features.popen_resource,
        directory_resource: generated_runtime_features.directory_resource,
        process_resource: generated_runtime_features.process_resource,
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

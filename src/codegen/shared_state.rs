//! Purpose:
//! Stores module-wide codegen artifacts that can be shared across function contexts.
//! Deduplicates runtime callable descriptors, wrappers, and invokers by semantic shape.
//!
//! Called from:
//! - `crate::codegen::block_emit::emit_module()` creates one state per generated module.
//! - `crate::codegen::lower_inst::callables` reuses emitted callable artifacts through it.
//!
//! Key details:
//! - Cached labels are global assembly entries emitted at their first call site.
//! - Descriptor invoker cache identity is the signature, the capture list and the
//!   string-result owner contract. Every invoker binds the same container layout, so two
//!   wrappers agreeing on those three can safely share one emitted body.
//! - Receiver-bearing descriptors cache only immutable templates; each call still captures its object.
//! - Boxed-callable selectors are queued by conversion policy and emitted after the bodies,
//!   so equivalent sites call one selector instead of each expanding every candidate.
//! - Owns the module-wide assembly label counter. It must not be per function: the readable part
//!   of a label is a lossy fragment of the PHP function/block name, so only a module-unique
//!   trailing id keeps two functions with similar names from emitting the same label.

use crate::codegen::callable_dispatch::{RuntimeCallableCase, RuntimeStaticMethodCallableCase};
use crate::ir::{
    CoreBuiltinOp, Function, Immediate, Module, Op, ResourceCleanupKind, RuntimeCallTarget, RuntimeFnId,
};
use crate::types::{FunctionSig, PhpType};

mod module_runtime;
mod module_callables;

/// Optional runtime families discovered while codegen lowers synthetic EIR functions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GeneratedRuntimeFeatures {
    pub(crate) handler_state: bool,
    pub(crate) object_clone: bool,
    pub(crate) addcslashes: bool,
    /// A generated wrapper (a callable, the eval bridge or the open runtime callable table)
    /// calls `popen()`, whose boxed resource needs `__rt_mixed_free_deep`'s pipe arm.
    pub(crate) popen_resource: bool,
    /// A generated wrapper calls `opendir()` or `dir()`, whose boxed resource needs
    /// `__rt_mixed_free_deep`'s directory arm.
    pub(crate) directory_resource: bool,
    /// A generated wrapper returns an owned process resource.
    pub(crate) process_resource: bool,
}

/// Module-wide artifacts emitted once and reused by every function lowering context.
#[derive(Default)]
pub(crate) struct SharedCodegenState {
    /// Oversized range guards share one owned diagnostic-string formatter.
    pub(super) range_size_message: bool,
    /// Immutable source-body facts shared with literal-only wrapper snapshots.
    module_runtime_facts: std::cell::OnceCell<module_runtime::ModuleRuntimeFacts>,
    /// Immutable function, extern and public include-group names shared by all contexts.
    module_callable_index: std::cell::OnceCell<module_callables::ModuleCallableIndex>,
    /// Global symbols whose local aliases can expose a persistent boxed reference wrapper.
    global_reference_names: std::cell::OnceCell<std::collections::HashSet<String>>,
    /// Descriptor argument adapters need the shared boxed-callable normalizer.
    pub(super) callable_argument_normalizer: bool,
    /// Descriptor invokers' coercive `int`/`float` parameter helpers have been emitted.
    pub(super) invoker_numeric_param_helpers: bool,
    /// Descriptor invokers' shared scalar-argument refusal routine has been emitted.
    pub(super) invoker_refuse_argument_helper: bool,
    generated_runtime_features: GeneratedRuntimeFeatures,
    /// Declared parameter contracts cached independently of emitted method bodies.
    pub(super) literal_methods: super::literal_method_index::LiteralMethodIndex,
    runtime_string_descriptor_cases:
        Vec<(Option<PhpType>, Option<Vec<String>>, bool, Vec<RuntimeCallableCase>)>,
    runtime_static_method_descriptor_cases:
        Vec<(Option<Vec<String>>, Vec<RuntimeStaticMethodCallableCase>)>,
    runtime_static_method_descriptor_case_entries: Vec<RuntimeStaticMethodCallableCase>,
    runtime_instance_method_descriptors: Vec<RuntimeInstanceMethodDescriptorCacheEntry>,
    runtime_callable_invokers: Vec<RuntimeCallableInvokerCacheEntry>,
    runtime_builtin_wrappers: Vec<RuntimeCallWrapperCacheEntry>,
    runtime_extern_wrappers: Vec<RuntimeCallWrapperCacheEntry>,
    /// Wrapper lowering only extends the literal pool. Reuse private module snapshots between
    /// wrappers instead of cloning every source body once for every builtin in the catalog.
    /// An active snapshot is removed from the pool, so recursive wrapper emission stays isolated.
    wrapper_modules: Vec<Module>,
    label_counter: usize,
    /// Memoized "does this module share the Mixed string-context ladder", indexed by mode.
    ///
    /// The predicate counts sites across every body in the module and is consulted at EVERY
    /// string context, so computing it per site is quadratic in module size. That is not
    /// theoretical here: an `eval()` program emits close to a million lines of assembly, and
    /// its sites would each rescan the whole instruction stream.
    mixed_string_sharing: [Option<bool>; 2],
    /// Memoized "does this module share the `count()` countable guard", for the same reason.
    count_guard_sharing: Option<bool>,
    /// Runtime-name Mixed property ladders shared by lexical scope and fetch mode.
    pub(super) property_read_helpers: Option<Vec<super::shared_property_read::ReadHelper>>,
    /// Repeated literal-name Mixed reads, keyed by lexical scope, name and fetch mode.
    pub(super) literal_property_read_helpers: Option<super::shared_literal_property_read::ReadPlan>,
    /// Repeated literal writes preserve their opcode, visibility and exact value contract.
    pub(super) literal_property_write_helpers: Option<super::shared_literal_property_write::WritePlan>,
    /// `--counters`: every non-synthetic PHP function prologue increments a BSS slot.
    pub(super) counters: bool,
    /// `--instrument`: every non-synthetic PHP function calls
    /// `elephc_instr_enter(id)`/`_exit(id)` around its body for exact timing.
    pub(super) instrument: crate::codegen::Instrumentation,
    /// `--probe`: the embedded symbol table `(data label, entry count)` main's
    /// prologue hands to `elephc_probe_init`. `None` unless the probe is enabled.
    pub(super) probe_table: Option<(String, usize)>,
    /// `--with-apm` without `--with-monitoring`: the probe counts transactions
    /// and carries no sampler, so main's prologue calls `elephc_probe_apm_init`.
    pub(crate) apm_only: bool,
    /// `--apm-collector`: the collector's address is embedded at
    /// `frame::APM_COLLECTOR_SYMBOL` for the APM init to read.
    pub(crate) apm_collector: bool,
    /// The probe's start-up text (`[apm]` rules, build identity) is embedded at
    /// `apm_init::APM_RULES_SYMBOL` for the prologue to publish to the probe.
    pub(crate) apm_rules: bool,
    /// Counted functions as `(display name, counter symbol)`, in emission order. Main's
    /// epilogue renders the exit dump from this list — main is emitted last, so the
    /// registry is complete by then.
    counter_registry: Vec<(String, String)>,
    /// Instrumented function names, in id order (id = index). Main emits the
    /// name table `elephc_instr_init` reads; main is emitted last, so it is
    /// complete by then.
    instr_registry: Vec<String>,
    /// Where each instrumented function is declared, `path:line`, in id order (empty
    /// when unknown). The profile names the function a query came from by it.
    instr_locations: Vec<String>,
    /// Classes whose module-level complete `ReflectionClass` builder was requested, as
    /// `(php symbol key, class name, label)` in request order. Builders are emitted after the
    /// module's bodies, and emitting one can request more (its members' declaring classes).
    reflection_class_builders: Vec<(String, String, String)>,
    /// How many of `reflection_class_builders` have been emitted.
    reflection_class_builders_emitted: usize,
    /// Boxed-callable selectors shared by every conversion site with the same policy, as
    /// `(key, label)` in request order. Emitted after the module's bodies; emitting one can
    /// request more (a builtin wrapper it reaches may convert its own callback).
    callable_selectors: Vec<(
        crate::codegen::lower_inst::callables::SharedCallableSelectorKey,
        String,
    )>,
    /// How many of `callable_selectors` have been emitted.
    callable_selectors_emitted: usize,
}

/// Reusable static descriptor template for one public instance method.
#[derive(Clone)]
pub(super) struct RuntimeInstanceMethodDescriptorTemplate {
    pub(super) descriptor_label: String,
}

/// Cache key and emitted template for one receiver-class/method/signature shape.
struct RuntimeInstanceMethodDescriptorCacheEntry {
    class_name: String,
    method_key: String,
    impl_class: String,
    signature: FunctionSig,
    template: RuntimeInstanceMethodDescriptorTemplate,
}

/// Cache key and label for one signature-compatible descriptor invoker body.
struct RuntimeCallableInvokerCacheEntry {
    signature: FunctionSig,
    captures: Vec<(String, PhpType, bool)>,
    owns_string_return: bool,
    php_return_status: bool,
    /// How the invoker checks boxed arguments bound to declared scalar parameters: 0 not at
    /// all, 1 always, 2 only for `strict_types=1` callers (an internal `ext/uri` method).
    scalar_guarded: u8,
    /// The static callee name a closure invoker's scalar-parameter `TypeError` uses, if any.
    guard_callee: Option<String>,
    /// The RESOLVED defaults the body materializes. Two signatures can be identical as ABI and
    /// still fold `self::`/`parent::` defaults differently in different class scopes, so the
    /// resolved values are part of the key rather than the declaring class name.
    defaults: crate::codegen::runtime_callable_invoker::InvokerDefaults,
    label: String,
}

/// Cache key and label for one synthetic builtin or extern entry wrapper.
struct RuntimeCallWrapperCacheEntry {
    name: String,
    signature: FunctionSig,
    strict_php: bool,
    /// Whether the wrapper raises its builtin's contract deprecation (see
    /// `RuntimeCallWrapperKind::Builtin`); extern wrappers never do.
    reports_deprecation: bool,
    label: String,
}

impl SharedCodegenState {
    /// Borrows an idle wrapper snapshot or clones one for a newly reached nesting depth.
    pub(super) fn take_wrapper_module(&mut self, module: &Module) -> Module {
        self.wrapper_modules.pop().unwrap_or_else(|| module.clone())
    }

    /// Retains a completed wrapper's private literal pool for the next independent wrapper.
    pub(super) fn recycle_wrapper_module(&mut self, module: Module) {
        self.wrapper_modules.push(module);
    }

    /// Returns the global label of `class_name`'s complete `ReflectionClass` builder,
    /// queuing the builder for emission the first time the class is asked for.
    pub(super) fn request_reflection_class_builder(&mut self, class_name: &str) -> String {
        let key = crate::names::php_symbol_key(class_name);
        if let Some((_, _, label)) =
            self.reflection_class_builders.iter().find(|(existing, _, _)| *existing == key)
        {
            return label.clone();
        }
        let label = format!(
            "__elephc_reflection_class_builder_{}_{}",
            self.reflection_class_builders.len(),
            crate::names::label_fragment(&key)
        );
        self.reflection_class_builders
            .push((key, class_name.to_string(), label.clone()));
        label
    }

    /// Takes the next requested `ReflectionClass` builder that has not been emitted yet,
    /// as `(class name, label)`.
    pub(super) fn next_pending_reflection_class_builder(&mut self) -> Option<(String, String)> {
        let (_, class_name, label) =
            self.reflection_class_builders.get(self.reflection_class_builders_emitted)?.clone();
        self.reflection_class_builders_emitted += 1;
        Some((class_name, label))
    }

    /// Returns the global label of the shared selector for `key`, queuing its body the first
    /// time a conversion site asks for that policy.
    pub(super) fn request_callable_selector(
        &mut self,
        key: &crate::codegen::lower_inst::callables::SharedCallableSelectorKey,
    ) -> String {
        // A selector expands the module's runtime-callable inventory, which can include the
        // `addcslashes()` builtin wrapper even when no direct EIR call names it.
        self.generated_runtime_features.addcslashes = true;
        if let Some((_, label)) = self.callable_selectors.iter().find(|(existing, _)| existing == key) {
            return label.clone();
        }
        let label = format!("_eir_callable_selector_{}", self.callable_selectors.len());
        self.callable_selectors.push((key.clone(), label.clone()));
        label
    }

    /// Takes the next requested shared callable selector that has not been emitted yet.
    pub(super) fn next_pending_callable_selector(
        &mut self,
    ) -> Option<(crate::codegen::lower_inst::callables::SharedCallableSelectorKey, String)> {
        let pending = self.callable_selectors.get(self.callable_selectors_emitted)?.clone();
        self.callable_selectors_emitted += 1;
        Some(pending)
    }

    /// Records dependencies introduced by a synthetic wrapper that was not present during the
    /// module's original EIR feature scan.
    pub(super) fn record_generated_runtime_features(&mut self, function: &Function) {
        for inst in &function.instructions {
            match inst.op {
                Op::RuntimeCall => {
                    let target = match inst.immediate {
                        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target)))
                        | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                            target,
                            ..
                        })) => Some(target),
                        _ => None,
                    };
                    self.generated_runtime_features.object_clone |=
                        target == Some(RuntimeFnId::CloneWith);
                    self.generated_runtime_features.addcslashes |=
                        target == Some(RuntimeFnId::Addcslashes);
                    // The same cleanup arms `runtime_features` enables for a call in the module.
                    match target.and_then(RuntimeFnId::resource_cleanup_kind) {
                        Some(ResourceCleanupKind::PopenPipe) => {
                            self.generated_runtime_features.popen_resource = true
                        }
                        Some(ResourceCleanupKind::Directory) => {
                            self.generated_runtime_features.directory_resource = true
                        }
                        Some(ResourceCleanupKind::Process) => {
                            self.generated_runtime_features.process_resource = true
                        }
                        Some(ResourceCleanupKind::StreamFd) | None => {}
                    }
                }
                Op::CoreBuiltin => {
                    let operation = match inst.immediate {
                        Some(Immediate::I64(value)) => CoreBuiltinOp::from_i64(value),
                        _ => None,
                    };
                    self.generated_runtime_features.handler_state |= matches!(
                        operation,
                        Some(
                            CoreBuiltinOp::RestoreErrorHandler
                                | CoreBuiltinOp::RestoreExceptionHandler
                                | CoreBuiltinOp::SetErrorHandler
                                | CoreBuiltinOp::SetExceptionHandler
                                | CoreBuiltinOp::GetErrorHandler
                                | CoreBuiltinOp::GetExceptionHandler
                        )
                    );
                }
                _ => {}
            }
        }
    }

    /// Reserves the runtime families the shared mixed-string ladder uses on its throw path.
    pub(super) fn require_mixed_string_runtime(&mut self) {
        self.generated_runtime_features.handler_state = true;
        self.generated_runtime_features.object_clone = true;
    }

    /// Returns optional runtime families introduced after the module-level EIR scan.
    pub(crate) fn generated_runtime_features(&self) -> GeneratedRuntimeFeatures {
        self.generated_runtime_features
    }

    /// Reserves the next module-unique assembly label id.
    ///
    /// Every generated local label ends in `_<id>` taken from this counter. Because the id is a
    /// decimal run terminated by the preceding `_`, it is recoverable from the finished label,
    /// which makes the whole label unique no matter how ambiguous its readable prefix is.
    pub(super) fn next_label_id(&mut self) -> usize {
        let id = self.label_counter;
        self.label_counter += 1;
        id
    }

    /// Returns the memoized string-context sharing decision for one mode, if already computed.
    pub(super) fn mixed_string_sharing(&self, mode_index: usize) -> Option<bool> {
        self.mixed_string_sharing[mode_index]
    }

    /// Records the string-context sharing decision so later sites reuse it.
    pub(super) fn set_mixed_string_sharing(&mut self, mode_index: usize, shares: bool) {
        self.mixed_string_sharing[mode_index] = Some(shares);
    }

    /// Returns the memoized `count()` guard sharing decision, if already computed.
    pub(super) fn count_guard_sharing(&self) -> Option<bool> {
        self.count_guard_sharing
    }

    /// Records the `count()` guard sharing decision so later sites reuse it.
    pub(super) fn set_count_guard_sharing(&mut self, shares: bool) {
        self.count_guard_sharing = Some(shares);
    }

    /// Records one counted function for the exit dump.
    pub(super) fn register_counter(&mut self, display_name: String, symbol: String) {
        self.counter_registry.push((display_name, symbol));
    }

    /// Returns the counted functions in emission order.
    pub(super) fn counter_registry(&self) -> &[(String, String)] {
        &self.counter_registry
    }

    /// Registers a PHP source function, reusing its id for private implementation variants.
    pub(super) fn register_instr(&mut self, display_name: String) -> usize {
        if let Some(id) = self.instr_registry.iter().position(|registered| *registered == display_name) {
            return id;
        }
        let id = self.instr_registry.len();
        self.instr_registry.push(display_name);
        self.instr_locations.push(String::new());
        id
    }

    /// Notes where function `id` is declared, unless a variant already did.
    pub(super) fn note_instr_location(&mut self, id: usize, location: String) {
        if let Some(slot) = self.instr_locations.get_mut(id) {
            if slot.is_empty() {
                *slot = location;
            }
        }
    }

    /// Returns the declaration locations in id order, parallel to `instr_registry`.
    pub(super) fn instr_locations(&self) -> &[String] {
        &self.instr_locations
    }

    /// Returns the instrumented function names in id order.
    pub(super) fn instr_registry(&self) -> &[String] {
        &self.instr_registry
    }

    /// Returns cached runtime string-callable cases for the requested specialization.
    pub(super) fn runtime_string_descriptor_cases(
        &self,
        source_arg_ty: Option<&PhpType>,
        candidate_names: Option<&[String]>,
        strict_php: bool,
    ) -> Option<Vec<RuntimeCallableCase>> {
        self.runtime_string_descriptor_cases
            .iter()
            .find(|(cached_ty, cached_names, cached_strict_php, _)| {
                cached_ty.as_ref() == source_arg_ty
                    && cached_names.as_deref() == candidate_names
                    && *cached_strict_php == strict_php
            })
            .map(|(_, _, _, cases)| cases.clone())
    }

    /// Stores runtime string-callable cases after their global wrappers are emitted.
    pub(super) fn cache_runtime_string_descriptor_cases(
        &mut self,
        source_arg_ty: Option<&PhpType>,
        candidate_names: Option<&[String]>,
        strict_php: bool,
        cases: &[RuntimeCallableCase],
    ) {
        self.runtime_string_descriptor_cases.push((
            source_arg_ty.cloned(),
            candidate_names.map(|names| names.to_vec()),
            strict_php,
            cases.to_vec(),
        ));
    }

    /// Returns the module-wide public static-method descriptor cases, if emitted.
    pub(super) fn runtime_static_method_descriptor_cases(
        &self,
        candidate_names: Option<&[String]>,
    ) -> Option<Vec<RuntimeStaticMethodCallableCase>> {
        self.runtime_static_method_descriptor_cases
            .iter()
            .find(|(cached_names, _)| cached_names.as_deref() == candidate_names)
            .map(|(_, cases)| cases.clone())
    }

    /// Stores public static-method descriptors for reuse by later call sites.
    pub(super) fn cache_runtime_static_method_descriptor_cases(
        &mut self,
        candidate_names: Option<&[String]>,
        cases: &[RuntimeStaticMethodCallableCase],
    ) {
        self.runtime_static_method_descriptor_cases.push((
            candidate_names.map(|names| names.to_vec()),
            cases.to_vec(),
        ));
    }

    /// Returns one static-method descriptor case already emitted for another target set.
    pub(super) fn runtime_static_method_descriptor_case(
        &self,
        php_name: &str,
    ) -> Option<RuntimeStaticMethodCallableCase> {
        self.runtime_static_method_descriptor_case_entries
            .iter()
            .find(|case| case.case.php_name.as_deref() == Some(php_name))
            .cloned()
    }

    /// Records one static-method descriptor case for reuse across candidate sets.
    pub(super) fn cache_runtime_static_method_descriptor_case(
        &mut self,
        case: &RuntimeStaticMethodCallableCase,
    ) {
        self.runtime_static_method_descriptor_case_entries
            .push(case.clone());
    }

    /// Returns an emitted receiver-captured descriptor template for one method shape.
    pub(super) fn runtime_instance_method_descriptor(
        &self,
        class_name: &str,
        method_key: &str,
        impl_class: &str,
        signature: &FunctionSig,
    ) -> Option<RuntimeInstanceMethodDescriptorTemplate> {
        self.runtime_instance_method_descriptors
            .iter()
            .find(|entry| {
                entry.class_name == class_name
                    && entry.method_key == method_key
                    && entry.impl_class == impl_class
                    && entry.signature == *signature
            })
            .map(|entry| entry.template.clone())
    }

    /// Stores a receiver-captured descriptor template after first emission.
    pub(super) fn cache_runtime_instance_method_descriptor(
        &mut self,
        class_name: &str,
        method_key: &str,
        impl_class: &str,
        signature: &FunctionSig,
        template: RuntimeInstanceMethodDescriptorTemplate,
    ) {
        self.runtime_instance_method_descriptors
            .push(RuntimeInstanceMethodDescriptorCacheEntry {
                class_name: class_name.to_string(),
                method_key: method_key.to_string(),
                impl_class: impl_class.to_string(),
                signature: signature.clone(),
                template,
            });
    }

    /// Returns an already-emitted descriptor invoker with the same ABI shape.
    pub(super) fn runtime_callable_invoker(
        &self,
        signature: &FunctionSig,
        captures: &[(String, PhpType, bool)],
        owns_string_return: bool,
        php_return_status: bool,
        defaults: &[Option<crate::codegen::runtime_callable_invoker::InvokerDefaultValue>],
        scalar_guarded: u8,
        guard_callee: Option<&str>,
    ) -> Option<String> {
        self.runtime_callable_invokers
            .iter()
            .find(|entry| {
                entry.signature == *signature
                    && entry.captures == captures
                    && entry.owns_string_return == owns_string_return
                    && entry.php_return_status == php_return_status
                    && entry.defaults == defaults
                    && entry.scalar_guarded == scalar_guarded
                    && entry.guard_callee.as_deref() == guard_callee
            })
            .map(|entry| entry.label.clone())
    }

    /// Records a descriptor invoker body for module-wide signature reuse.
    pub(super) fn cache_runtime_callable_invoker(
        &mut self,
        signature: &FunctionSig,
        captures: &[(String, PhpType, bool)],
        owns_string_return: bool,
        php_return_status: bool,
        defaults: &[Option<crate::codegen::runtime_callable_invoker::InvokerDefaultValue>],
        scalar_guarded: u8,
        guard_callee: Option<&str>,
        label: &str,
    ) {
        self.runtime_callable_invokers
            .push(RuntimeCallableInvokerCacheEntry {
                signature: signature.clone(),
                captures: captures.to_vec(),
                owns_string_return,
                php_return_status,
                scalar_guarded,
                guard_callee: guard_callee.map(str::to_string),
                defaults: defaults.to_vec(),
                label: label.to_string(),
            });
    }

    /// Returns a previously emitted synthetic builtin wrapper for the same signature.
    pub(super) fn runtime_builtin_wrapper(
        &self,
        name: &str,
        signature: &FunctionSig,
        strict_php: bool,
        reports_deprecation: bool,
    ) -> Option<String> {
        cached_runtime_call_wrapper(
            &self.runtime_builtin_wrappers,
            name,
            signature,
            strict_php,
            reports_deprecation,
        )
    }

    /// Records a synthetic builtin wrapper for module-wide reuse.
    pub(super) fn cache_runtime_builtin_wrapper(
        &mut self,
        name: &str,
        signature: &FunctionSig,
        strict_php: bool,
        reports_deprecation: bool,
        label: &str,
    ) {
        cache_runtime_call_wrapper(
            &mut self.runtime_builtin_wrappers,
            name,
            signature,
            strict_php,
            reports_deprecation,
            label,
        );
    }

    /// Returns a previously emitted synthetic extern wrapper for the same signature.
    pub(super) fn runtime_extern_wrapper(
        &self,
        name: &str,
        signature: &FunctionSig,
    ) -> Option<String> {
        cached_runtime_call_wrapper(&self.runtime_extern_wrappers, name, signature, false, false)
    }

    /// Records a synthetic extern wrapper for module-wide reuse.
    pub(super) fn cache_runtime_extern_wrapper(
        &mut self,
        name: &str,
        signature: &FunctionSig,
        label: &str,
    ) {
        cache_runtime_call_wrapper(
            &mut self.runtime_extern_wrappers,
            name,
            signature,
            false,
            false,
            label,
        );
    }
}

/// Looks up a cached synthetic call wrapper by PHP name and ABI signature.
fn cached_runtime_call_wrapper(
    entries: &[RuntimeCallWrapperCacheEntry],
    name: &str,
    signature: &FunctionSig,
    strict_php: bool,
    reports_deprecation: bool,
) -> Option<String> {
    entries
        .iter()
        .find(|entry| {
            entry.name == name
                && entry.signature == *signature
                && entry.strict_php == strict_php
                && entry.reports_deprecation == reports_deprecation
        })
        .map(|entry| entry.label.clone())
}

/// Adds one synthetic call wrapper to its module-wide cache.
fn cache_runtime_call_wrapper(
    entries: &mut Vec<RuntimeCallWrapperCacheEntry>,
    name: &str,
    signature: &FunctionSig,
    strict_php: bool,
    reports_deprecation: bool,
    label: &str,
) {
    entries.push(RuntimeCallWrapperCacheEntry {
        name: name.to_string(),
        signature: signature.clone(),
        strict_php,
        reports_deprecation,
        label: label.to_string(),
    });
}


#[cfg(test)]
mod numeric_closure_identity_tests {
    use super::SharedCodegenState;

    /// One source function keeps one profiling id across multiple native entry variants.
    #[test]
    fn numeric_closure_calls_share_instrumentation_source_id() {
        let mut shared = SharedCodegenState::default();
        assert_eq!(shared.register_instr("closure".into()), 0);
        assert_eq!(shared.register_instr("other".into()), 1);
        assert_eq!(shared.register_instr("closure".into()), 0);
        assert_eq!(shared.instr_registry(), ["closure", "other"]);
    }
}

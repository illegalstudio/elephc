//! Purpose:
//! Defines the opaque eval context storage layout and initializes all registries.
//!
//! Called from:
//! - Public context construction and every context method family.
//!
//! Key details:
//! - Generated code only passes this value opaquely; Rust owns every internal collection.

use super::*;
use crate::errors::EvalStatus;

/// One installed eval user error handler and its accepted level mask.
#[derive(Clone, Copy)]
pub(crate) struct EvalErrorHandlerState {
    pub(crate) callback: RuntimeCellHandle,
    pub(crate) levels: i64,
}

/// One PHP handler retained by Magician for a process signal.
#[derive(Clone, Copy)]
pub enum EvalPcntlSignalHandler {
    /// Native `SIG_DFL` or `SIG_IGN` disposition value.
    Disposition(i64),
    /// Runtime callable cell retained while the handler remains registered.
    Callable(RuntimeCellHandle),
}

/// Process-level eval context passed opaquely across the C ABI.
///
/// Generated code never inspects this layout directly; it only passes pointers
/// back to the eval bridge. Keeping a concrete Rust type here lets the bridge
/// grow dynamic registries without exposing them to generated assembly.
pub struct ElephcEvalContext {
    pub(super) abi_version: u32,
    pub(super) abi_owner_count: usize,
    pub(super) teardown_active: bool,
    pub(super) native_catalog_generation: u64,
    pub(super) native_catalog_ready: bool,
    pub(super) native_catalog_registration_failed: bool,
    /// Numeric evals admitted without catalog registration in this activation.
    pub(super) native_catalog_deferrals: u16,
    /// Sticky fallback after one fragment can retain or invoke indirect scope state.
    pub(super) scope_sync_requires_full: bool,
    /// The next expression evaluated is the operand of a probe (`isset`, `empty`, `??`).
    pub(super) quiet_read: bool,
    /// The last postfix chain node evaluated was skipped by a `?->` short circuit.
    pub(super) chain_stopped: bool,
    /// What the latest string offset write stored: its byte, or `None` for a refused offset.
    pub(crate) string_offset_written: Option<Option<u8>>,
    /// Set while the next element read feeds an update: `true` for `++` and `--`.
    pub(crate) element_update_read: Option<bool>,
    pub(super) classes: HashMap<String, EvalClass>,
    pub(super) class_aliases: HashMap<String, EvalClassAlias>,
    pub(super) declared_class_names: SharedNative<Vec<String>>,
    pub(super) interfaces: HashMap<String, EvalInterface>,
    pub(super) declared_interface_names: SharedNative<Vec<String>>,
    pub(super) traits: HashMap<String, EvalTrait>,
    pub(super) declared_trait_names: SharedNative<Vec<String>>,
    pub(super) enums: HashMap<String, EvalEnum>,
    pub(super) declared_enum_names: Vec<String>,
    pub(super) enum_cases: HashMap<(String, String), RuntimeCellHandle>,
    pub(super) enum_case_values: HashMap<(String, String), RuntimeCellHandle>,
    pub(super) constants: HashMap<String, RuntimeCellHandle>,
    /// Original spelling of each eval-defined constant, keyed by its folded lookup key.
    pub(super) constant_names: HashMap<String, String>,
    pub(super) native_global_constants: SharedNative<HashMap<String, EvalNativeGlobalConstant>>,
    pub(super) native_user_constants: SharedNative<HashMap<String, EvalNativeUserConstant>>,
    pub(super) generic_templates: HashMap<String, crate::eval_ir::EvalGenericTemplate>,
    pub(super) generic_specializations: HashSet<String>,
    pub(super) generic_methods: HashMap<String, crate::eval_ir::EvalClassMethod>,
    pub(super) local_reference_types: HashMap<usize, EvalLocalReferenceTypes>,
    pub(super) local_reference_retirements: crate::ffi::array_references::ArrayReferenceRetirements,
    pub(super) functions: HashMap<String, EvalFunction>,
    pub(super) closures: HashMap<String, EvalClosure>,
    pub(super) closure_objects: HashMap<u64, EvalClosureObjectTarget>,
    pub(super) next_closure_id: usize,
    pub(super) native_functions: SharedNative<HashMap<String, NativeFunction>>,
    pub(super) native_methods: SharedNative<HashMap<(String, String), NativeCallableSignature>>,
    pub(super) native_static_methods: SharedNative<HashMap<(String, String), NativeCallableSignature>>,
    pub(super) native_constructors: SharedNative<HashMap<String, NativeCallableSignature>>,
    pub(super) native_declaration_sites: SharedNative<HashMap<String, NativeDeclarationSite>>,
    pub(super) native_class_parents: SharedNative<HashMap<String, String>>,
    pub(super) native_class_attributes: SharedNative<HashMap<String, Vec<EvalAttribute>>>,
    pub(super) native_method_attributes: SharedNative<HashMap<(String, String), Vec<EvalAttribute>>>,
    pub(super) native_constant_attributes: SharedNative<HashMap<(String, String), Vec<EvalAttribute>>>,
    pub(super) native_interface_properties: SharedNative<HashMap<String, Vec<(String, EvalInterfaceProperty)>>>,
    pub(super) native_abstract_properties: SharedNative<HashMap<String, Vec<(String, EvalInterfaceProperty)>>>,
    pub(super) native_property_types: SharedNative<HashMap<(String, String), EvalParameterType>>,
    pub(super) native_property_defaults: SharedNative<HashMap<(String, String), NativeCallableDefault>>,
    pub(super) native_property_default_errors: SharedNative<HashMap<(String, String), String>>,
    pub(super) native_class_default_errors: SharedNative<HashMap<String, String>>,
    pub(super) native_property_attributes: SharedNative<HashMap<(String, String), Vec<EvalAttribute>>>,
    pub(super) static_locals: HashMap<(String, String), RuntimeCellHandle>,
    pub(super) static_properties: HashMap<(String, String), RuntimeCellHandle>,
    pub(super) static_property_aliases: HashMap<(String, String), EvalReferenceTarget>,
    pub(super) class_constants: HashMap<(String, String), RuntimeCellHandle>,
    /// Instance property defaults each eval class evaluated when it was initialized, by
    /// (class, property storage name); a new object copies them.
    pub(super) instance_defaults: HashMap<(String, String), RuntimeCellHandle>,
    pub(super) included_files: HashSet<String>,
    pub(super) included_file_order: Vec<String>,
    pub(super) included_main_file: Option<String>,
    /// `declare(strict_types=...)` for the eval fragment currently executing.
    pub(super) strict_types: bool,
    pub(super) error_reporting: i64,
    pub(super) error_handler: Option<EvalErrorHandlerState>,
    pub(super) error_handler_stack: Vec<Option<EvalErrorHandlerState>>,
    pub(super) exception_handler: Option<RuntimeCellHandle>,
    pub(super) exception_handler_stack: Vec<Option<RuntimeCellHandle>>,
    pub(super) dynamic_objects: HashMap<u64, String>,
    pub(super) dynamic_destructing_objects: HashSet<u64>,
    pub(super) dynamic_destructed_objects: HashSet<u64>,
    pub(super) clone_reinitialized_properties: HashMap<u64, HashSet<String>>,
    pub(super) dynamic_property_aliases: HashMap<(u64, String), EvalReferenceTarget>,
    /// When each instance and static property alias was bound, for PHP's order of type checks.
    pub(super) dynamic_property_alias_order: HashMap<(u64, String), u64>,
    /// Statics also keep the class name as written, to name a compiled property in errors.
    pub(super) static_property_alias_order: HashMap<(String, String), (u64, String)>,
    /// Reference cells of compiled typed statics that evaluated code bound by reference.
    pub(super) native_static_reference_cells:
        HashMap<(String, String), (RuntimeCellHandle, u64, String)>,
    pub(super) array_element_aliases: HashMap<usize, EvalArrayReferenceAliases>,
    pub(super) array_reference_retirements: crate::ffi::array_references::ArrayReferenceRetirements,
    pub(super) array_cursors: HashMap<usize, EvalArrayCursor>,
    pub(super) pcntl_foreign_callables: HashMap<
        usize,
        (RuntimeCellHandle, pcntl_runtime::EvalPcntlContextLease),
    >,
    /// Sticky capability: foreign callable metadata has entered this context.
    pub(super) may_have_foreign_pcntl_callables: bool,
    pub(super) dynamic_initialized_properties: HashSet<(u64, String)>,
    pub(super) eval_reflection_attributes: HashMap<u64, EvalReflectionAttributeMetadata>,
    pub(super) eval_reflection_classes: HashMap<u64, String>,
    pub(super) eval_reflection_functions: HashMap<u64, String>,
    pub(super) eval_reflection_function_closure_targets: HashMap<u64, EvalClosureObjectTarget>,
    pub(super) eval_reflection_methods: HashMap<u64, (String, String)>,
    pub(super) eval_reflection_properties: HashMap<u64, (String, String)>,
    pub(super) eval_dynamic_reflection_properties: HashSet<u64>,
    pub(super) eval_reflection_class_constants: HashMap<u64, (String, String, u64)>,
    pub(super) eval_static_callables: HashMap<usize, EvalStaticCallableMetadata>,
    pub(super) eval_object_callables: HashMap<usize, EvalObjectCallableMetadata>,
    pub(super) global_scope: Option<*mut ElephcEvalScope>,
    pub(super) function_stack: Vec<String>,
    pub(super) function_args_stack: Vec<EvalBacktraceFrame>,
    /// Set while the engine, not PHP code, is entering a callable (an `array_map()` callback).
    pub(super) engine_call: bool,
    pub(super) eval_backtrace_boundaries: Vec<(usize, EvalBacktraceFrame)>,
    pub(super) fibers: super::activation::EvalFiberFrames,
    /// Superglobals that some evaluated fragment names.
    pub(super) named_superglobals: std::collections::HashSet<&'static str>,
    pub(super) class_stack: Vec<String>,
    pub(super) called_class_stack: Vec<String>,
    pub(super) magic_stack: Vec<EvalMagicScope>,
    pub(super) pending_throw: Option<RuntimeCellHandle>,
    pub(super) spl_autoload_extensions: String,
    pub(super) streams: EvalStreamResources,
    pub(super) json_last_error: i64,
    pub(super) json_last_error_msg: String,
    pub(super) default_timezone: String,
    pub(super) call_file: String,
    pub(super) call_dir: String,
    pub(super) call_line: i64,
    pub(super) file_magic_override: Option<String>,
    /// Deprecation notices captured during eager constant-expression evaluation.
    pub(super) deprecation_notices: super::deprecation_notices::EvalDeprecationNotices,
    /// Class lookups made by the override checks of the class being bound early, if any.
    /// The checks only hold a shared context, hence the cell. A record left open by a panic is
    /// replaced by the next bind, so the cell is safe to carry across `catch_unwind`.
    pub(super) override_lookups:
        std::panic::AssertUnwindSafe<std::cell::RefCell<Option<super::override_lookups::EvalOverrideLookups>>>,
}

impl ElephcEvalContext {
    /// Creates a context using the current eval bridge ABI version.
    pub fn new() -> Self {
        Self {
            abi_version: ABI_VERSION,
            abi_owner_count: 1,
            teardown_active: false,
            native_catalog_generation: 0,
            native_catalog_ready: false,
            native_catalog_registration_failed: false,
            native_catalog_deferrals: 0,
            scope_sync_requires_full: false,
            quiet_read: false,
            chain_stopped: false,
            string_offset_written: None,
            element_update_read: None,
            classes: HashMap::new(),
            class_aliases: HashMap::new(),
            declared_class_names: SharedNative::default(),
            interfaces: HashMap::new(),
            declared_interface_names: SharedNative::default(),
            traits: HashMap::new(),
            declared_trait_names: SharedNative::default(),
            enums: HashMap::new(),
            declared_enum_names: Vec::new(),
            enum_cases: HashMap::new(),
            enum_case_values: HashMap::new(),
            constants: HashMap::new(),
            constant_names: HashMap::new(),
            native_global_constants: SharedNative::default(),
            native_user_constants: SharedNative::default(),
            generic_templates: HashMap::new(),
            generic_specializations: HashSet::new(),
            generic_methods: HashMap::new(),
            local_reference_types: HashMap::new(),
            local_reference_retirements: Default::default(),
            functions: HashMap::new(),
            closures: HashMap::new(),
            closure_objects: HashMap::new(),
            next_closure_id: 0,
            native_functions: SharedNative::default(),
            native_methods: SharedNative::default(),
            native_static_methods: SharedNative::default(),
            native_constructors: SharedNative::default(),
            native_declaration_sites: SharedNative::default(),
            native_class_parents: SharedNative::default(),
            native_class_attributes: SharedNative::default(),
            native_method_attributes: SharedNative::default(),
            native_constant_attributes: SharedNative::default(),
            native_interface_properties: SharedNative::default(),
            native_abstract_properties: SharedNative::default(),
            native_property_types: SharedNative::default(),
            native_property_defaults: SharedNative::default(),
            native_property_default_errors: SharedNative::default(),
            native_class_default_errors: SharedNative::default(),
            native_property_attributes: SharedNative::default(),
            static_locals: HashMap::new(),
            static_properties: HashMap::new(),
            static_property_aliases: HashMap::new(),
            class_constants: HashMap::new(),
            instance_defaults: HashMap::new(),
            included_files: HashSet::new(),
            included_file_order: Vec::new(),
            included_main_file: None,
            strict_types: false,
            error_reporting: crate::eval_php_profile::eval_all_error_mask(),
            error_handler: None,
            error_handler_stack: Vec::new(),
            exception_handler: None,
            exception_handler_stack: Vec::new(),
            dynamic_objects: HashMap::new(),
            dynamic_destructing_objects: HashSet::new(),
            dynamic_destructed_objects: HashSet::new(),
            clone_reinitialized_properties: HashMap::new(),
            dynamic_property_aliases: HashMap::new(),
            dynamic_property_alias_order: HashMap::new(),
            static_property_alias_order: HashMap::new(),
            native_static_reference_cells: HashMap::new(),
            array_element_aliases: HashMap::new(),
            array_reference_retirements: Default::default(),
            array_cursors: HashMap::new(),
            pcntl_foreign_callables: HashMap::new(),
            may_have_foreign_pcntl_callables: false,
            dynamic_initialized_properties: HashSet::new(),
            eval_reflection_attributes: HashMap::new(),
            eval_reflection_classes: HashMap::new(),
            eval_reflection_functions: HashMap::new(),
            eval_reflection_function_closure_targets: HashMap::new(),
            eval_reflection_methods: HashMap::new(),
            eval_reflection_properties: HashMap::new(),
            eval_dynamic_reflection_properties: HashSet::new(),
            eval_reflection_class_constants: HashMap::new(),
            eval_static_callables: HashMap::new(),
            eval_object_callables: HashMap::new(),
            global_scope: None,
            function_stack: Vec::new(),
            function_args_stack: Vec::new(),
            engine_call: false,
            eval_backtrace_boundaries: Vec::new(),
            fibers: Default::default(),
            named_superglobals: Default::default(),
            class_stack: Vec::new(),
            called_class_stack: Vec::new(),
            magic_stack: Vec::new(),
            pending_throw: None,
            spl_autoload_extensions: String::from(".inc,.php"),
            streams: EvalStreamResources::default(),
            json_last_error: 0,
            json_last_error_msg: String::from("No error"),
            default_timezone: String::from("UTC"),
            call_file: String::new(),
            call_dir: String::new(),
            call_line: 0,
            file_magic_override: None,
            deprecation_notices: Default::default(),
            override_lookups: Default::default(),
        }
    }

    /// Creates a context with an explicit ABI version for compatibility tests.
    #[cfg(test)]
    pub fn for_abi_version(abi_version: u32) -> Self {
        Self {
            abi_version,
            abi_owner_count: 1,
            teardown_active: false,
            native_catalog_generation: 0,
            native_catalog_ready: false,
            native_catalog_registration_failed: false,
            native_catalog_deferrals: 0,
            scope_sync_requires_full: false,
            quiet_read: false,
            chain_stopped: false,
            string_offset_written: None,
            element_update_read: None,
            classes: HashMap::new(),
            class_aliases: HashMap::new(),
            declared_class_names: SharedNative::default(),
            interfaces: HashMap::new(),
            declared_interface_names: SharedNative::default(),
            traits: HashMap::new(),
            declared_trait_names: SharedNative::default(),
            enums: HashMap::new(),
            declared_enum_names: Vec::new(),
            enum_cases: HashMap::new(),
            enum_case_values: HashMap::new(),
            constants: HashMap::new(),
            constant_names: HashMap::new(),
            native_global_constants: SharedNative::default(),
            native_user_constants: SharedNative::default(),
            generic_templates: HashMap::new(),
            generic_specializations: HashSet::new(),
            generic_methods: HashMap::new(),
            local_reference_types: HashMap::new(),
            local_reference_retirements: Default::default(),
            functions: HashMap::new(),
            closures: HashMap::new(),
            closure_objects: HashMap::new(),
            next_closure_id: 0,
            native_functions: SharedNative::default(),
            native_methods: SharedNative::default(),
            native_static_methods: SharedNative::default(),
            native_constructors: SharedNative::default(),
            native_declaration_sites: SharedNative::default(),
            native_class_parents: SharedNative::default(),
            native_class_attributes: SharedNative::default(),
            native_method_attributes: SharedNative::default(),
            native_constant_attributes: SharedNative::default(),
            native_interface_properties: SharedNative::default(),
            native_abstract_properties: SharedNative::default(),
            native_property_types: SharedNative::default(),
            native_property_defaults: SharedNative::default(),
            native_property_default_errors: SharedNative::default(),
            native_class_default_errors: SharedNative::default(),
            native_property_attributes: SharedNative::default(),
            static_locals: HashMap::new(),
            static_properties: HashMap::new(),
            static_property_aliases: HashMap::new(),
            class_constants: HashMap::new(),
            instance_defaults: HashMap::new(),
            included_files: HashSet::new(),
            included_file_order: Vec::new(),
            included_main_file: None,
            strict_types: false,
            error_reporting: crate::eval_php_profile::eval_all_error_mask(),
            error_handler: None,
            error_handler_stack: Vec::new(),
            exception_handler: None,
            exception_handler_stack: Vec::new(),
            dynamic_objects: HashMap::new(),
            dynamic_destructing_objects: HashSet::new(),
            dynamic_destructed_objects: HashSet::new(),
            clone_reinitialized_properties: HashMap::new(),
            dynamic_property_aliases: HashMap::new(),
            dynamic_property_alias_order: HashMap::new(),
            static_property_alias_order: HashMap::new(),
            native_static_reference_cells: HashMap::new(),
            array_element_aliases: HashMap::new(),
            array_reference_retirements: Default::default(),
            array_cursors: HashMap::new(),
            pcntl_foreign_callables: HashMap::new(),
            may_have_foreign_pcntl_callables: false,
            dynamic_initialized_properties: HashSet::new(),
            eval_reflection_attributes: HashMap::new(),
            eval_reflection_classes: HashMap::new(),
            eval_reflection_functions: HashMap::new(),
            eval_reflection_function_closure_targets: HashMap::new(),
            eval_reflection_methods: HashMap::new(),
            eval_reflection_properties: HashMap::new(),
            eval_dynamic_reflection_properties: HashSet::new(),
            eval_reflection_class_constants: HashMap::new(),
            eval_static_callables: HashMap::new(),
            eval_object_callables: HashMap::new(),
            global_scope: None,
            function_stack: Vec::new(),
            function_args_stack: Vec::new(),
            engine_call: false,
            eval_backtrace_boundaries: Vec::new(),
            fibers: Default::default(),
            named_superglobals: Default::default(),
            class_stack: Vec::new(),
            called_class_stack: Vec::new(),
            magic_stack: Vec::new(),
            pending_throw: None,
            spl_autoload_extensions: String::from(".inc,.php"),
            streams: EvalStreamResources::default(),
            json_last_error: 0,
            json_last_error_msg: String::from("No error"),
            default_timezone: String::from("UTC"),
            call_file: String::new(),
            call_dir: String::new(),
            call_line: 0,
            file_magic_override: None,
            deprecation_notices: Default::default(),
            override_lookups: Default::default(),
        }
    }

    /// Returns the ABI version this context was created for.
    pub const fn abi_version(&self) -> u32 {
        self.abi_version
    }

    /// Adds one opaque ABI owner that can keep this heap context alive past its frame.
    pub(crate) fn retain_abi_owner(&mut self) -> Result<(), EvalStatus> {
        self.abi_owner_count = self
            .abi_owner_count
            .checked_add(1)
            .ok_or(EvalStatus::RuntimeFatal)?;
        Ok(())
    }

    /// Reports whether a deferred context acquired a new opaque ABI callback owner.
    pub(crate) fn has_abi_owners(&self) -> bool {
        self.abi_owner_count != 0
    }

    /// Drops every ABI owner at once, when the request that held them is over.
    pub(crate) fn forget_abi_owners(&mut self) {
        self.abi_owner_count = 0;
        self.teardown_active = false;
    }

    /// Drops one opaque ABI owner and reports whether the heap context can be destroyed.
    pub(crate) fn release_abi_owner(&mut self) -> bool {
        if self.abi_owner_count == 0 {
            return false;
        }
        self.abi_owner_count -= 1;
        self.abi_owner_count == 0
    }

    /// Returns the strict-types mode of the eval fragment currently executing.
    pub(crate) fn strict_types(&self) -> bool {
        self.strict_types
    }

    /// Sets the strict-types mode for the eval fragment currently executing.
    pub(crate) fn set_strict_types(&mut self, strict_types: bool) {
        self.strict_types = strict_types;
    }
}

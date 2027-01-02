//! Purpose:
//! Defines the top-level EIR module, data pool, extern declarations, and
//! metadata tables needed by later lowering/codegen phases.
//!
//! Called from:
//! - Future AST-to-EIR lowering and the EIR-to-ASM backend.
//!
//! Key details:
//! - Runtime helper bodies remain outside EIR; modules reference runtime
//!   features and metadata needed to select/link helpers.

use std::collections::{HashMap, HashSet};

use crate::codegen::platform::Target;
use crate::codegen::RuntimeFeatures;
use crate::ir::function::{Function, FunctionId};
use crate::ir::types::IrType;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, Visibility};
use crate::types::{
    ClassInfo, EnumInfo, ExternAbiType, ExternClassInfo, FunctionSig, InterfaceInfo,
    PackedClassInfo, PhpType,
};

/// Data-pool identifier shared by string, float, and name tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DataId(u32);

impl DataId {
    /// Creates a data identifier from its raw zero-based table index.
    pub fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the raw zero-based table index represented by this identifier.
    pub fn as_raw(self) -> u32 {
        self.0
    }
}

/// Method metadata retained for standalone trait reflection.
#[derive(Debug, Clone)]
pub struct TraitMethodInfo {
    /// The method's spelling as declared in the trait, for reflected metadata.
    ///
    /// Lookup is keyed case-insensitively, but `ReflectionMethod::getName()` must report the
    /// declaration rather than the lookup key (issue #571), and a trait's declarations are not
    /// reachable from the using class's `method_decls`.
    pub declared_name: String,
    /// Position in the trait's declaration, independent of hash-map iteration order.
    pub declaration_order: usize,
    pub signature: FunctionSig,
    /// Source defaults preserve lexical constant names after semantic defaults are normalized.
    pub source_defaults: Vec<Option<Expr>>,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_final: bool,
    pub is_abstract: bool,
    /// The declaration's source span. Trait composition copies the declaration into every
    /// using class unchanged, so a class method with this span IS the imported trait method,
    /// while a class's own override of the same name has its own span.
    pub span: crate::span::Span,
}

/// One generated PHP 8.5 `clone()` property-override applicator.
///
/// Each entry names the synthetic EIR function that applies an override array to a clone of
/// exactly one runtime class, resolved from one profile of PHP invocation scopes. Backend clone
/// lowering dispatches on the clone's runtime class id and the invocation-site scope id and then
/// calls `function_name` with `(clone, overrides)`.
#[derive(Debug, Clone)]
pub struct CloneOverrideApplicator {
    /// Dense runtime class id of the cloned object this applicator serves.
    pub class_id: u64,
    /// PHP class name matching `class_id`, used for receiver typing in backend call staging.
    pub class_name: String,
    /// Dense class ids of the invocation scopes this applicator body is exact for.
    ///
    /// Several scopes share one body whenever they resolve every override name identically.
    pub scope_class_ids: Vec<u64>,
    /// Whether this body also serves global scope and every scope unrelated to `class_name`.
    pub is_default_scope: bool,
    /// EIR function name of the applicator body.
    pub function_name: String,
}

/// One native closure entry specialized for an explicit binding visibility scope.
#[derive(Debug, Clone)]
pub struct ClosureScopeVariant {
    /// Requested runtime class id, or global visibility when absent.
    pub scope_class_id: Option<u32>,
    /// Original and previously rebound entries with the same capture layout and body.
    pub source_names: Vec<String>,
    /// Function entry compiled with the requested lexical scope.
    pub function_name: String,
    /// Number of trailing capture parameters in the callable descriptor.
    pub capture_count: usize,
}

/// Complete EIR module for one compile target.
#[derive(Debug, Clone)]
pub struct Module {
    pub target: Target,
    pub source_path: Option<String>,
    /// Physical file of each source identity used by this module's instructions.
    ///
    /// Lowering copies `Span::registered_source_paths()` here because the source table is
    /// thread-local while codegen may run on another thread. Kept per module so parallel
    /// compilations never share identities.
    pub source_paths: std::collections::HashMap<u32, String>,
    /// The distinct files of `source_paths`, the entry script first: what a run-time site number
    /// (see [`Module::packed_site`]) indexes.
    pub source_files: Vec<String>,
    /// The position in `source_files` of each source identity; the entry script's are left out.
    source_file_ids: std::collections::HashMap<u32, u32>,
    /// Raw doc-comment text keyed by `class:<name>`, `method:<class>::<method>`,
    /// `property:<class>::<name>`, `constant:<class>::<name>` or `function:<name>`.
    ///
    /// The front end recovers comments from physical source text and lowering copies the
    /// entries here while spans and paths are still local to the compile thread.
    pub doc_comments: HashMap<String, String>,
    /// Optional mbstring startup arguments: effective core encodings followed by raw INI pairs.
    /// These belong to user assembly, never the reusable runtime object.
    pub mbstring_startup: Option<Vec<Vec<u8>>>,
    /// Canonical PHP source paths compiled into this binary, in include order.
    pub included_files: Vec<String>,
    /// Literal `$GLOBALS['name']` keys written anywhere in the program AST.
    ///
    /// Every function's read path consults this program-wide set, because PHP's global symbol
    /// table is shared across scopes even when the writer sits in a sibling function. The write
    /// paths still use it only to recognize names that have program storage; reads never add
    /// to it, so a missing key keeps PHP's undefined-variable warning.
    pub program_global_write_names: HashSet<String>,
    /// `--probe` build key, embedded as `_elephc_probe_key` so the probe endpoint
    /// can prove the binary's identity through the HMAC handshake. `None` unless
    /// `--probe` is set.
    pub probe_key: Option<[u8; 32]>,
    /// `--apm-collector host:port`: where a `--with-apm` build sends its
    /// transaction counters, embedded for `elephc_probe_apm_init`.
    pub apm_collector: Option<String>,
    /// What the probe reads at start, one item per line: the `[apm] include` / `exclude`
    /// patterns of the project's `elephc.toml` (`+pattern`, `-pattern`) and the build's
    /// identity (`@<unix seconds> <label>`). `None` when the probe is not linked.
    pub apm_rules: Option<String>,
    pub functions: Vec<Function>,
    /// Whether reflectors are the prelude's PHP classes; codegen may run on another thread than
    /// the front end, so the choice travels with the module.
    pub reflection_prelude: bool,
    pub class_methods: Vec<Function>,
    pub closures: Vec<Function>,
    /// Entry remapping for explicit-scope binds whose source closure is selected at runtime.
    pub closure_scope_variants: Vec<ClosureScopeVariant>,
    pub fiber_wrappers: Vec<Function>,
    pub callback_wrappers: Vec<Function>,
    pub extern_callback_trampolines: Vec<Function>,
    pub runtime_callable_invokers: Vec<Function>,
    pub data: DataPool,
    pub extern_decls: Vec<ExternDecl>,
    pub callable_param_sigs: HashMap<(String, String), FunctionSig>,
    /// Function names written as string literals where a declared `callable` keeps the
    /// string. Runtime string dispatch must reach each of them, including builtins it would
    /// not resolve from an arbitrary runtime name.
    pub declared_callable_names: std::collections::BTreeSet<String>,
    pub class_table: ClassTable,
    pub enum_table: EnumTable,
    pub interface_table: InterfaceTable,
    pub trait_table: TraitTable,
    pub declared_class_names: Vec<String>,
    pub declared_interface_names: Vec<String>,
    pub declared_trait_names: Vec<String>,
    pub declared_trait_source_lines: HashMap<String, u32>,
    /// Full declaration span of each user trait, for reflection file/line metadata.
    pub declared_trait_spans: HashMap<String, crate::span::Span>,
    pub declared_trait_uses: HashMap<String, Vec<String>>,
    pub declared_trait_method_names: HashMap<String, Vec<String>>,
    /// Class methods imported from traits, including aliases, before lexical provenance is lost.
    pub imported_trait_method_names: HashMap<String, HashSet<String>>,
    pub declared_trait_methods: HashMap<String, HashMap<String, TraitMethodInfo>>,
    pub declared_trait_property_names: HashMap<String, Vec<String>>,
    pub declared_trait_properties: HashMap<String, Vec<crate::parser::ast::ClassProperty>>,
    pub declared_trait_constant_names: HashMap<String, Vec<String>>,
    pub declared_trait_constants: HashMap<String, HashMap<String, crate::parser::ast::Expr>>,
    pub declared_trait_constant_types:
        HashMap<String, HashMap<String, crate::parser::ast::TypeExpr>>,
    pub declared_trait_constant_visibilities: HashMap<String, HashMap<String, Visibility>>,
    pub declared_trait_final_constants: HashMap<String, HashSet<String>>,
    /// Prescanned global constant values used by EIR lowering and eval metadata registration.
    pub global_constants: HashMap<String, (ExprKind, PhpType)>,
    /// User-declared global constant names, separated from the seeded builtin inventory.
    pub user_defined_constants: Vec<String>,
    pub class_infos: HashMap<String, ClassInfo>,
    pub interface_infos: HashMap<String, InterfaceInfo>,
    pub enum_infos: HashMap<String, EnumInfo>,
    pub extern_class_infos: HashMap<String, ExternClassInfo>,
    pub packed_class_infos: HashMap<String, PackedClassInfo>,
    pub packed_layouts: PackedLayoutTable,
    pub extern_globals: HashMap<String, PhpType>,
    pub required_runtime_features: RuntimeFeatures,
    /// True when this module is being lowered for a `--web` compile. Threaded
    /// down from the CLI flag (`CliConfig.web`, mirroring what
    /// `codegen_ir::block_emit::emit_module` receives) so lowering can gate
    /// request-superglobal (`$_SERVER`/`$_SESSION`/…) type seeding: only
    /// `--web` builds pre-initialize the shared `_eir_global_*` storage for
    /// those names, so a non-web read/write must not assume a live Hash
    /// pointer is already there.
    pub web: bool,
    /// The web entry bootstraps a retained application after fork rather than per request.
    pub web_application: bool,
    /// The checker's fact that the program can build objects of its own classes from data it
    /// does not write itself (`unserialize()` by any spelling, the session decoder, PDO and
    /// mysqli object fetches; `eval()` is tracked by the eval-demand analysis instead); see
    /// `Module::can_hydrate_objects`.
    pub checker_hydrates_objects: bool,
    /// Generated `clone()` property-override applicators, sorted by class id then scope id.
    pub clone_override_applicators: Vec<CloneOverrideApplicator>,
}

impl Module {
    /// Returns the class tree a constructorless allocation is restricted to, if any.
    ///
    /// `__elephc_array_iterator_allocate` names `ArrayIterator` here: only that class and its
    /// descendants can reach it, so codegen and metadata collection skip every other class.
    pub fn constructorless_required_parent(&self, inst: &crate::ir::Instruction) -> Option<&str> {
        if inst.op != crate::ir::Op::DynamicObjectNewWithoutConstructorMixed {
            return None;
        }
        let Some(crate::ir::Immediate::Data(data)) = inst.immediate else {
            return None;
        };
        self.data
            .class_names
            .get(data.as_raw() as usize)
            .map(|name| name.trim_start_matches('\\'))
    }

    /// Replaces the checker-only `DeclaredCallable` type by its `Mixed` storage everywhere
    /// codegen reads PHP types: function parameters, returns, locals, values and instruction
    /// results, plus extern declarations.
    ///
    /// EIR lowering is the last stage that distinguishes a declared callable from `mixed`.
    pub fn erase_declared_callable_types(&mut self) {
        let erase = |ty: &mut PhpType| *ty = ty.erase_declared_callable();
        for function in self
            .functions
            .iter_mut()
            .chain(self.class_methods.iter_mut())
            .chain(self.closures.iter_mut())
            .chain(self.fiber_wrappers.iter_mut())
            .chain(self.callback_wrappers.iter_mut())
            .chain(self.extern_callback_trampolines.iter_mut())
            .chain(self.runtime_callable_invokers.iter_mut())
        {
            erase(&mut function.return_php_type);
            function.params.iter_mut().for_each(|param| erase(&mut param.php_type));
            function.locals.iter_mut().for_each(|local| erase(&mut local.php_type));
            function.values.iter_mut().for_each(|value| erase(&mut value.php_type));
            function
                .instructions
                .iter_mut()
                .for_each(|inst| erase(&mut inst.result_php_type));
        }
        for decl in &mut self.extern_decls {
            erase(&mut decl.return_php_type);
            decl.params.iter_mut().for_each(|param| erase(&mut param.php_type));
        }
    }

    /// Creates an empty module for the given target.
    pub fn new(target: Target) -> Self {
        Self {
            target,
            source_path: None,
            source_paths: HashMap::new(),
            source_files: Vec::new(),
            source_file_ids: HashMap::new(),
            doc_comments: HashMap::new(),
            mbstring_startup: None,
            included_files: Vec::new(),
            program_global_write_names: HashSet::new(),
            probe_key: None,
            apm_collector: None,
            apm_rules: None,
            functions: Vec::new(),
            reflection_prelude: false,
            class_methods: Vec::new(),
            closures: Vec::new(),
            closure_scope_variants: Vec::new(),
            fiber_wrappers: Vec::new(),
            callback_wrappers: Vec::new(),
            extern_callback_trampolines: Vec::new(),
            runtime_callable_invokers: Vec::new(),
            data: DataPool::default(),
            extern_decls: Vec::new(),
            callable_param_sigs: HashMap::new(),
            declared_callable_names: std::collections::BTreeSet::new(),
            class_table: ClassTable::default(),
            enum_table: EnumTable::default(),
            interface_table: InterfaceTable::default(),
            trait_table: TraitTable::default(),
            declared_class_names: Vec::new(),
            declared_interface_names: Vec::new(),
            declared_trait_names: Vec::new(),
            declared_trait_source_lines: HashMap::new(),
            declared_trait_spans: HashMap::new(),
            declared_trait_uses: HashMap::new(),
            declared_trait_method_names: HashMap::new(),
            imported_trait_method_names: HashMap::new(),
            declared_trait_methods: HashMap::new(),
            declared_trait_property_names: HashMap::new(),
            declared_trait_properties: HashMap::new(),
            declared_trait_constant_names: HashMap::new(),
            declared_trait_constants: HashMap::new(),
            declared_trait_constant_types: HashMap::new(),
            declared_trait_constant_visibilities: HashMap::new(),
            declared_trait_final_constants: HashMap::new(),
            global_constants: HashMap::new(),
            user_defined_constants: Vec::new(),
            class_infos: HashMap::new(),
            interface_infos: HashMap::new(),
            enum_infos: HashMap::new(),
            extern_class_infos: HashMap::new(),
            packed_class_infos: HashMap::new(),
            packed_layouts: PackedLayoutTable::default(),
            extern_globals: HashMap::new(),
            required_runtime_features: RuntimeFeatures::none(),
            web: false,
            web_application: false,
            checker_hydrates_objects: false,
            clone_override_applicators: Vec::new(),
        }
    }

    /// Adds a user function and returns its module-local identifier.
    pub fn add_function(&mut self, mut function: Function) -> FunctionId {
        let id = FunctionId::from_raw(self.functions.len() as u32);
        function.set_id(id);
        self.functions.push(function);
        id
    }

    /// Adds a closure function and returns its closure-table identifier.
    pub fn add_closure(&mut self, mut function: Function) -> FunctionId {
        let id = FunctionId::from_raw(self.closures.len() as u32);
        function.set_id(id);
        self.closures.push(function);
        id
    }

    /// Returns whether any function-like body calls one typed PCNTL runtime operation.
    ///
    /// `pcntl_async_signals()` makes the backend dispatch pending signal handlers after every
    /// instruction, so optimizations that assume no user code runs between two instructions
    /// must check it module-wide.
    pub(crate) fn uses_pcntl_runtime(&self, target: crate::ir::PcntlRuntime) -> bool {
        self.functions
            .iter()
            .chain(self.class_methods.iter())
            .chain(self.closures.iter())
            .chain(self.fiber_wrappers.iter())
            .chain(self.callback_wrappers.iter())
            .chain(self.extern_callback_trampolines.iter())
            .chain(self.runtime_callable_invokers.iter())
            .any(|function| {
                function.instructions.iter().any(|inst| {
                    matches!(
                        inst.immediate,
                        Some(crate::ir::Immediate::RuntimeCall(
                            crate::ir::RuntimeCallTarget::Pcntl(found)
                        )) if found == target
                    )
                })
            })
    }

    /// Iterates every function-like body: functions, methods, closures and generated wrappers.
    pub(crate) fn function_bodies(&self) -> impl Iterator<Item = &Function> + '_ {
        self.functions
            .iter()
            .chain(self.class_methods.iter())
            .chain(self.closures.iter())
            .chain(self.fiber_wrappers.iter())
            .chain(self.callback_wrappers.iter())
            .chain(self.extern_callback_trampolines.iter())
            .chain(self.runtime_callable_invokers.iter())
    }

    /// Returns whether the program can build objects of its own classes from a payload, so every
    /// declared class must stay represented in the runtime class tables.
    ///
    /// This is the one fact behind both the checker's typing of untyped properties as `mixed`
    /// and the lowering/codegen decisions that keep classes and SPL hooks for runtime-named
    /// hydration: the checker's AST walk (every spelling of `unserialize`, including a string
    /// literal or first-class callable handed to `array_map` or `call_user_func`, the session
    /// decoder, PDO and mysqli object fetches; not `eval()`) or a lowered direct call of the runtime
    /// unserializer. The reflection prelude decodes its own metadata, which holds no object.
    pub(crate) fn can_hydrate_objects(&self) -> bool {
        self.checker_hydrates_objects
            || self
                .function_bodies()
                .filter(|function| {
                    !(self.reflection_prelude && function.name.starts_with("__elephc_refl_"))
                })
                .flat_map(|function| function.instructions.iter())
                .any(|inst| {
                    matches!(
                        inst.immediate,
                        Some(crate::ir::Immediate::RuntimeCall(
                            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::Unserialize)
                                | crate::ir::RuntimeCallTarget::ProfiledFunction {
                                    target: crate::ir::RuntimeFnId::Unserialize,
                                    ..
                                }
                        ))
                    )
                })
    }

    /// Installs the physical file of each source identity and numbers the distinct files.
    pub(crate) fn set_source_paths(&mut self, paths: std::collections::HashMap<u32, String>) {
        let entry = self.source_path.clone().or_else(|| paths.get(&0).cloned());
        let included: std::collections::BTreeSet<_> =
            paths.values().filter(|path| Some(*path) != entry.as_ref()).cloned().collect();
        self.source_files = std::iter::once(entry.unwrap_or_else(|| "Unknown".to_string())).chain(included).collect();
        self.source_file_ids = paths
            .iter()
            .filter_map(|(id, path)| {
                let file = self.source_files.iter().skip(1).position(|file| file == path)?;
                Some((*id, file as u32 + 1))
            })
            .collect();
        self.source_paths = paths;
    }

    /// Returns the number of the file `span` lies in: its position in `source_files`.
    pub(crate) fn source_file_id(&self, span: crate::span::Span) -> i64 {
        self.source_file_ids.get(&span.source_id()).copied().map_or(0, i64::from)
    }

    /// Returns `span`'s line in the low half and its file's number in the high half: how
    /// generated code records where a call was made. In a program without includes this is the
    /// plain line. A call the compiler wrote keeps its synthetic number, by which the trace
    /// readers recognize it and leave the frame's file and line out; they never print it.
    pub(crate) fn packed_site(&self, span: crate::span::Span) -> i64 {
        self.source_file_id(span) << 32 | i64::from(span.line)
    }

    /// Returns whether any emitted EIR body can request a PHP Core backtrace.
    ///
    /// Codegen publishes per-frame backtrace activations only when this holds. It is
    /// deliberately conservative: a frame that only collects surplus arguments for
    /// `func_get_args()` (the core prelude's `ErrorException::__construct` does) counts too.
    pub(crate) fn uses_php_backtrace(&self) -> bool {
        self.calls_php_backtrace()
            || self
                .function_bodies()
                .any(Function::keeps_backtrace_argument_snapshot)
    }

    /// Returns whether a backtrace or generated diagnostic observes the physical PHP call chain.
    ///
    /// A backtrace requested any other way (a `debug_backtrace` callable string, a descriptor)
    /// makes the argument-introspection pass give EVERY PHP frame an argument snapshot, which
    /// `Function::keeps_backtrace_argument_snapshot` reports per body. The inliner combines the
    /// two: it keeps every method call when this holds, and never splices a body that keeps a
    /// snapshot, so a method frame a backtrace could list always stays a real frame.
    pub(crate) fn calls_php_backtrace(&self) -> bool {
        if self.required_runtime_features.eval_bridge {
            return true;
        }
        self.function_bodies()
            .flat_map(|function| function.instructions.iter())
            .any(|inst| {
                inst.op == crate::ir::Op::CoreBuiltin
                    && matches!(
                        inst.immediate,
                        Some(crate::ir::Immediate::I64(selector))
                            if matches!(
                                crate::ir::CoreBuiltinOp::from_i64(selector),
                                Some(
                                    crate::ir::CoreBuiltinOp::DebugBacktrace
                                        | crate::ir::CoreBuiltinOp::CoroutineBacktrace
                                        | crate::ir::CoreBuiltinOp::DebugPrintBacktrace
                                        | crate::ir::CoreBuiltinOp::DiagnosticCallerLine
                                )
                            )
                    )
            })
    }
}

/// Deterministic literal/name pool used by IR immediates and printer output.
#[derive(Debug, Clone, Default)]
pub struct DataPool {
    pub strings: Vec<String>,
    pub float_literals: Vec<f64>,
    pub global_names: Vec<String>,
    pub function_names: Vec<String>,
    pub class_names: Vec<String>,
    pub method_names: Vec<String>,
    pub property_names: Vec<String>,
}

impl DataPool {
    /// Interns a string literal and returns its stable data identifier.
    pub fn intern_string(&mut self, value: &str) -> DataId {
        intern_string_vec(&mut self.strings, value)
    }

    /// Interns a floating-point literal by exact bit pattern.
    pub fn intern_float(&mut self, value: f64) -> DataId {
        if let Some(idx) = self
            .float_literals
            .iter()
            .position(|existing| existing.to_bits() == value.to_bits())
        {
            return DataId::from_raw(idx as u32);
        }
        let id = DataId::from_raw(self.float_literals.len() as u32);
        self.float_literals.push(value);
        id
    }

    /// Interns a global symbol name and returns its stable data identifier.
    pub fn intern_global_name(&mut self, value: &str) -> DataId {
        intern_string_vec(&mut self.global_names, value)
    }

    /// Interns a function name and returns its stable data identifier.
    pub fn intern_function_name(&mut self, value: &str) -> DataId {
        intern_string_vec(&mut self.function_names, value)
    }

    /// Interns a class name and returns its stable data identifier.
    pub fn intern_class_name(&mut self, value: &str) -> DataId {
        intern_string_vec(&mut self.class_names, value)
    }
}

/// Interns `value` into a string vector and returns its zero-based index.
fn intern_string_vec(values: &mut Vec<String>, value: &str) -> DataId {
    if let Some(idx) = values.iter().position(|existing| existing == value) {
        return DataId::from_raw(idx as u32);
    }
    let id = DataId::from_raw(values.len() as u32);
    values.push(value.to_string());
    id
}

/// C-facing extern function declaration referenced by EIR.
#[derive(Debug, Clone)]
pub struct ExternDecl {
    pub name: String,
    pub params: Vec<ExternParamDecl>,
    pub return_type: IrType,
    pub return_php_type: PhpType,
    /// Declared C shape of the return slot; drives register normalization after the call.
    pub return_abi: ExternAbiType,
    pub link_libs: Vec<String>,
}

/// One extern function parameter.
#[derive(Debug, Clone)]
pub struct ExternParamDecl {
    pub name: String,
    pub ir_type: IrType,
    pub php_type: PhpType,
    /// Declared C shape of the parameter; narrow integers are extended by the caller.
    pub abi: ExternAbiType,
}

/// Minimal class metadata table placeholder for Phase 02.
#[derive(Debug, Clone, Default)]
pub struct ClassTable {
    pub names: Vec<String>,
}

/// Minimal enum metadata table placeholder for Phase 02.
#[derive(Debug, Clone, Default)]
pub struct EnumTable {
    pub names: Vec<String>,
}

/// Minimal interface metadata table placeholder for Phase 02.
#[derive(Debug, Clone, Default)]
pub struct InterfaceTable {
    pub names: Vec<String>,
}

/// Minimal trait metadata table placeholder for Phase 04 introspection.
#[derive(Debug, Clone, Default)]
pub struct TraitTable {
    pub names: Vec<String>,
}

/// Minimal packed-layout metadata table placeholder for Phase 02.
#[derive(Debug, Clone, Default)]
pub struct PackedLayoutTable {
    pub names: Vec<String>,
}

/// How each class on a chain orders the properties it declares: the class is depth 0, its
/// parent 1, and so on, and each depth carries that class's own declaration order (trait
/// imports included, bound after the own declarations). Keyed by the folded symbol key of
/// the declared spelling, so any case variant of a declaring class finds its row.
pub type PropertyRankTable = HashMap<String, (usize, HashMap<String, usize>)>;

/// Resolves a reflection class name against the class table the PHP way: case-insensitively
/// and ignoring leading separators, returning the declared spelling with its metadata.
///
/// Shared by the codegen and ir_lower reflection paths so `getDefaultProperties()` and
/// `getStaticProperties()` resolve class names identically.
pub fn resolve_reflection_class_info<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    class_name: &str,
) -> Option<(&'a str, &'a ClassInfo)> {
    let key = php_symbol_key(class_name.trim_start_matches('\\'));
    classes
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate.trim_start_matches('\\')) == key)
        .map(|(name, info)| (name.as_str(), info))
}

/// Builds the property rank table for `class_name` and its ancestors, walking the chain once
/// per listing rather than once per property.
///
/// The class's property lists follow the inherited storage layout, which puts an ancestor's
/// properties first and keeps a redeclared property in its ancestor's slot; PHP lists a
/// class's own properties before its parent's, in the order the class declares them. Both
/// reflection listings read this one table so their orderings cannot drift apart.
pub fn reflection_property_rank_table(
    classes: &HashMap<String, ClassInfo>,
    class_name: &str,
) -> PropertyRankTable {
    let mut table = PropertyRankTable::new();
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    let mut depth = 0;
    while let Some(name) = current {
        let resolved = resolve_reflection_class_info(classes, &name);
        let order = resolved
            .map(|(_, info)| {
                info.property_initialization_order
                    .iter()
                    .enumerate()
                    .map(|(index, property)| (property.clone(), index))
                    .collect()
            })
            .unwrap_or_default();
        table
            .entry(php_symbol_key(name.trim_start_matches('\\')))
            .or_insert((depth, order));
        current = resolved.and_then(|(_, info)| info.parent.clone());
        depth += 1;
    }
    table
}

/// Returns a property's rank: its declaring class's depth, then its position in that class's
/// own declaration order. An unknown declaring class counts as the class itself, and a
/// property missing from the order sorts last.
pub fn reflection_property_rank(
    table: &PropertyRankTable,
    class_name: &str,
    declaring_class: Option<&str>,
    property_name: &str,
) -> (usize, usize) {
    let declaring = declaring_class.unwrap_or(class_name);
    table
        .get(&php_symbol_key(declaring.trim_start_matches('\\')))
        .map(|(depth, order)| (*depth, order.get(property_name).copied().unwrap_or(usize::MAX)))
        .unwrap_or((0, usize::MAX))
}

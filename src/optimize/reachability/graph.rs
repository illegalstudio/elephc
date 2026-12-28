//! Purpose:
//! Indexes source declarations and computes their conservative fixed-point reachability.
//! Separates executable roots from dependency edges held by declaration bodies.
//!
//! Called from:
//! - `crate::optimize::reachability::prune_unreachable_declarations()`.
//!
//! Key details:
//! - Dynamic hazards widen roots only after their behaviorally reachable declaration is scanned.
//! - Method-name dispatch is deliberately conservative across all live class-like declarations.
//! - Scoped parent edges stay class-specific while preserving matching slots on the whole vtable lineage.
//! - Checker-injected interface contracts retain implementations even without source interface AST.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use super::inventory::PreludeGroup;
use crate::parser::ast::Stmt;
use crate::types::CheckResult;

use super::usage::{self, Hazards, Usage};
use super::PruneOptions;

mod index;

/// Final declaration keep-sets produced by the fixed-point graph walk.
#[derive(Clone, Debug, Default)]
pub struct Reachability {
    pub functions: HashSet<String>,
    pub classes: HashSet<String>,
    pub methods: HashSet<(String, String, bool)>,
    pub externs: HashSet<String>,
    pub hazards: Hazards,
    /// Free functions whose bodies can execute (declaration-only probe roots are excluded).
    pub behavioral_functions: HashSet<String>,
    /// Source classes whose shells are behaviorally rooted (not only declaration-probed).
    pub behavioral_classes: HashSet<String>,
    /// `(class, method, is_static)` entries whose bodies can execute.
    pub behavioral_methods: HashSet<(String, String, bool)>,
    /// Non-behavioral interface implementations that codegen still must emit for live classes.
    pub emission_required_methods: HashSet<(String, String, bool)>,
    /// Free functions whose bodies execute only through an emitted declaration method.
    pub emission_required_functions: HashSet<String>,
    /// Classes referenced by emitted dependency bodies whose defaults/constants stay intact.
    pub emission_required_classes: HashSet<String>,
    /// Classes instantiated by emitted dependency bodies whose hooks and defaults emit too.
    pub emission_instantiated_classes: HashSet<String>,
    /// Extern functions referenced by executable code, whose link libraries stay required.
    pub behavioral_externs: HashSet<String>,
    /// Extern functions referenced by emitted dependency bodies, whose libraries stay required.
    pub emission_externs: HashSet<String>,
    /// Classes whose `get_class_vars()` probe preserves property/constant defaults.
    pub introspection_default_classes: HashSet<String>,
    /// Trait names mapped to the class-like declarations using them, transitively.
    pub trait_users: HashMap<String, HashSet<String>>,
    /// Effective declaring owner per `(class, method, is_static)`, from the checker's
    /// implementation maps, so an overridden trait method is not kept live on behalf of a user
    /// that resolves the same name to its own declaration.
    pub method_implementations: HashMap<(String, String, bool), String>,
}

impl Reachability {
    /// Returns whether one class-like declaration's property/constant defaults must survive
    /// because executable, introspected, or emitted code may read them.
    pub fn preserves_class_defaults(&self, key: &str) -> bool {
        self.behavioral_classes.contains(key)
            || self.introspection_default_classes.contains(key)
            || self.emission_required_classes.contains(key)
            || self.emission_instantiated_classes.contains(key)
    }
}

/// Indexed declarations and their deferred dependency summaries.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeclarationIndex {
    pub(crate) functions: HashMap<String, IndexedCallable>,
    pub(crate) classes: HashMap<String, ClassNode>,
    pub(crate) checker_methods: HashMap<(String, String, bool), IndexedCallable>,
    pub(crate) externs: HashSet<String>,
    pub(crate) packed_classes: HashSet<String>,
    pub(crate) extern_classes: HashSet<String>,
    pub(crate) function_variants: HashMap<String, Vec<String>>,
}

/// Indexed declaration metadata for one function or method: contract/signature usage and
/// executable body usage kept separate so declaration-only shells contribute only contracts.
#[derive(Clone, Debug, Default)]
pub(crate) struct IndexedCallable {
    pub(crate) shell: Usage,
    pub(crate) body: Usage,
}

/// Indexed metadata for one source class, enum, interface, or trait.
#[derive(Clone, Debug)]
pub(crate) struct ClassNode {
    pub(crate) kind: ClassKind,
    pub(crate) usage: Usage,
    pub(crate) body_usage: Usage,
    pub(crate) methods: HashMap<(String, bool), IndexedCallable>,
    pub(crate) parent: Option<String>,
    pub(crate) interfaces: Vec<String>,
    pub(crate) traits: Vec<String>,
}

/// Source class-like category used for conservative interface/trait method roots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClassKind {
    Class,
    Enum,
    Interface,
    Trait,
}

/// Declarations whose bodies can execute, rather than being retained only for structural metadata.
#[derive(Clone, Debug, Default)]
struct BehavioralReachability {
    functions: HashSet<String>,
    classes: HashSet<String>,
    methods: HashSet<(String, String, bool)>,
    externs: HashSet<String>,
    referenced_methods: HashSet<(String, bool)>,
    instantiated_classes: HashSet<String>,
}

/// Computes reachable declarations from executable, export, forced-prelude, and hazard roots.
pub fn compute(
    program: &[Stmt],
    check_result: &CheckResult,
    options: &PruneOptions<'_>,
) -> Reachability {
    compute_with_prelude_hazard_policy(program, check_result, options, false)
}

/// Computes reachability for scanner stub-stripping without letting compiler-prelude bodies
/// widen user declarations through their internal dynamic-call hazards.
pub fn compute_without_prelude_hazards(
    program: &[Stmt],
    check_result: &CheckResult,
    options: &PruneOptions<'_>,
) -> Reachability {
    compute_with_prelude_hazard_policy(program, check_result, options, true)
}

/// Shared reachability driver; `suppress_prelude_hazards` scopes widening hazards away from
/// declarations owned by injected prelude groups for scanner stub analysis.
fn compute_with_prelude_hazard_policy(
    program: &[Stmt],
    check_result: &CheckResult,
    options: &PruneOptions<'_>,
    suppress_prelude_hazards: bool,
) -> Reachability {
    let call_signatures = usage::CallSignatureIndex::from_check_result(check_result);
    let index = DeclarationIndex::build_with_signatures(
        program,
        check_result,
        &call_signatures,
    );
    let executable_usage = usage::scan_executable_program(program, &call_signatures);
    let (prelude_functions, prelude_classes, prelude_methods) = if suppress_prelude_hazards {
        let mut functions = HashSet::new();
        let mut classes = HashSet::new();
        let mut methods = HashSet::new();
        for group in options.inventory.groups.values() {
            functions.extend(group.functions.iter().cloned());
            classes.extend(group.classes.iter().cloned());
            methods.extend(group.methods.iter().cloned());
        }
        (functions, classes, methods)
    } else {
        (HashSet::new(), HashSet::new(), HashSet::new())
    };
    let mut state = GraphState::new(
        index,
        executable_usage.hazards,
        options.inventory.internal_callable_methods(),
        options.inventory.groups.values().cloned().collect(),
        check_result,
        prelude_functions,
        prelude_classes,
        prelude_methods,
    );
    state.apply_usage(executable_usage, true, false);
    // A class or trait statement whose trait binding compares defaults that read a deprecated
    // constant raises that notice when execution reaches it, used or not.
    let mut statement_roots = usage::Usage::default();
    for (name, defaults) in &check_result.trait_collision_defaults {
        if defaults.iter().any(|collision| {
            let mut reads = false;
            crate::ir_lower::visit_constant_reads(&collision.default, &mut |_| reads = true);
            reads
        }) {
            statement_roots.classes.insert(php_symbol_key(name));
        }
    }
    state.apply_usage(statement_roots, true, false);
    // Backend-only prelude helpers have no AST reference; their owning prelude recorded them so
    // the EIR lowering that calls them still finds a declaration.
    for name in options.inventory.required_functions() {
        state.reach.functions.insert(name.clone());
        state.behavioral.functions.insert(name);
    }
    // A builtin named as a literal where a declared `callable` keeps the string is invoked
    // through a wrapper that calls the XML or GMP prelude helpers directly, exactly like a
    // call to the builtin; root those helpers the way the call's own scan does.
    for name in &check_result.declared_callable_names {
        let key = php_symbol_key(name.trim_start_matches('\\'));
        let helpers = crate::builtins::xml::prelude_helpers_for(&key)
            .iter()
            .copied()
            .chain(crate::builtins::gmp::prelude_helpers_for(&key))
            .chain(crate::builtins::sodium::prelude_helpers_for(&key))
            .chain(crate::builtins::system::prelude_helpers_for(&key).iter().copied());
        for helper in helpers {
            let helper = php_symbol_key(helper);
            state.reach.functions.insert(helper.clone());
            state.behavioral.functions.insert(helper);
        }
    }
    // An extern class is C struct layout metadata with no emitted code. Besides `ptr_cast<T>`
    // (recorded by the usage scan) it is named through types the scan does not walk: `ptr<T>`
    // in extern function signatures and in fields of other extern classes. Keeping every
    // declared one costs nothing and keeps `$ptr->field` lowering able to find the layout.
    state.reach.classes.extend(state.index.extern_classes.iter().cloned());
    for name in options.exported_functions {
        let name = php_symbol_key(name);
        if let Some((class, method)) = name.split_once("::") {
            state.reach.classes.insert(class.to_string());
            state.behavioral.classes.insert(class.to_string());
            if let Some(node) = state.index.classes.get(class) {
                for (candidate, is_static) in node.methods.keys().filter(|(candidate, _)| candidate == method) {
                    let key = (class.to_string(), candidate.clone(), *is_static);
                    state.reach.methods.insert(key.clone());
                    state.behavioral.methods.insert(key);
                }
            }
            continue;
        }
        state.reach.functions.insert(name.clone());
        state.behavioral.functions.insert(name);
    }
    for group in options
        .inventory
        .groups
        .values()
        .filter(|group| options.forced_groups.contains(&group.id))
    {
        state.reach.functions.extend(group.functions.iter().cloned());
        state.reach.classes.extend(group.classes.iter().cloned());
        state.reach.methods.extend(group.methods.iter().cloned());
        state.reach.externs.extend(group.externs.iter().cloned());
        state.behavioral.functions.extend(group.functions.iter().cloned());
        state.behavioral.classes.extend(group.classes.iter().cloned());
        state.behavioral.methods.extend(group.methods.iter().cloned());
        state.behavioral.externs.extend(group.externs.iter().cloned());
    }
    if options.eval_forced {
        state.keep_everything();
    }
    state.apply_global_hazards();
    state.fixed_point();
    let behavioral = std::mem::take(&mut state.behavioral);
    let mut reach = state.reach;
    reach.behavioral_functions = behavioral.functions;
    reach.behavioral_classes = behavioral.classes;
    reach.behavioral_methods = behavioral.methods;
    reach.emission_required_methods = std::mem::take(&mut state.emission_required_methods);
    reach.emission_required_functions = std::mem::take(&mut state.emission_functions);
    reach.emission_required_classes = std::mem::take(&mut state.emission_required_classes);
    reach.emission_instantiated_classes =
        std::mem::take(&mut state.emission_instantiated_classes);
    reach.behavioral_externs = behavioral.externs;
    reach.emission_externs = std::mem::take(&mut state.emission_externs);
    reach.introspection_default_classes =
        std::mem::take(&mut state.introspection_default_classes);
    reach.trait_users = collect_trait_users(&state.index);
    reach.method_implementations = state.checker_method_implementations.clone();
    retain_embedded_packed_classes(&mut reach, check_result);
    reach
}

/// Builds the transitive trait-to-user relation from indexed class-like declarations.
fn collect_trait_users(index: &DeclarationIndex) -> HashMap<String, HashSet<String>> {
    let direct: HashMap<String, HashSet<String>> = index
        .classes
        .iter()
        .filter(|(_, node)| !node.traits.is_empty())
        .map(|(class, node)| (class.clone(), node.traits.iter().cloned().collect()))
        .collect();
    let mut users: HashMap<String, HashSet<String>> = HashMap::new();
    for class in direct.keys() {
        let mut stack: Vec<String> = direct[class].iter().cloned().collect();
        let mut visited = HashSet::new();
        while let Some(trait_key) = stack.pop() {
            if !visited.insert(trait_key.clone()) {
                continue;
            }
            users.entry(trait_key.clone()).or_default().insert(class.clone());
            if let Some(upstream) = direct.get(&trait_key) {
                stack.extend(upstream.iter().cloned());
            }
        }
    }
    users
}

/// Keeps every packed class embedded in, or pointed to by, a field of a reachable packed class,
/// and every packed class a reachable extern function, an extern global or an extern class field
/// names as `ptr<T>`.
///
/// A nested packed field (`packed class Body { public Vec2 $pos; }`) or a typed pointer field
/// (`public ptr<Vec2> $p;`) names its record type only in the outer declaration, which carries no
/// code and no graph edges, so `Vec2` would be pruned while `Body` survives and `$b[0]->pos->x`
/// or `$b[0]->p->x` would lower against a missing layout. Extern declarations name pointer
/// targets the same way (`extern function make(): ptr<Vec2>;`, `extern global ptr<Vec2> $g;`,
/// `extern class Holder { public ptr<Vec2> $p; }`, kept whole by `compute`), so their packed
/// targets seed the closure too. Packed classes hold only POD fields, so closing
/// over their field types after the fixed point is complete.
fn retain_embedded_packed_classes(reach: &mut Reachability, check_result: &CheckResult) {
    let packed: HashMap<String, &crate::types::PackedClassInfo> = check_result
        .packed_classes
        .iter()
        .map(|(name, info)| (php_symbol_key(name), info))
        .collect();
    let mut pending: Vec<String> = reach
        .classes
        .iter()
        .filter(|key| packed.contains_key(*key))
        .cloned()
        .collect();
    let extern_types = check_result
        .extern_functions
        .iter()
        .filter(|(name, _)| reach.externs.contains(&php_symbol_key(name)))
        .flat_map(|(_, sig)| {
            sig.params.iter().map(|(_, ty)| ty).chain(std::iter::once(&sig.return_type))
        })
        .chain(check_result.extern_globals.values())
        .chain(
            check_result
                .extern_classes
                .values()
                .flat_map(|info| info.fields.iter().map(|field| &field.php_type)),
        );
    for ty in extern_types {
        let crate::types::PhpType::Pointer(Some(inner)) = ty else {
            continue;
        };
        let inner_key = php_symbol_key(crate::names::pointer_target_leaf(inner));
        if packed.contains_key(&inner_key) && reach.classes.insert(inner_key.clone()) {
            pending.push(inner_key);
        }
    }
    while let Some(key) = pending.pop() {
        let Some(info) = packed.get(&key) else {
            continue;
        };
        for field in &info.fields {
            let (crate::types::PhpType::Packed(inner)
            | crate::types::PhpType::Pointer(Some(inner))) = &field.php_type
            else {
                continue;
            };
            let inner_key = php_symbol_key(crate::names::pointer_target_leaf(inner));
            if packed.contains_key(&inner_key) && reach.classes.insert(inner_key.clone()) {
                pending.push(inner_key);
            }
        }
    }
}

struct GraphState {
    index: DeclarationIndex,
    reach: Reachability,
    behavioral: BehavioralReachability,
    structural_referenced_methods: HashSet<(String, bool)>,
    scoped_methods: HashSet<(String, String, bool)>,
    behavioral_scoped_methods: HashSet<(String, String, bool)>,
    instantiated_classes: HashSet<String>,
    scanned_functions: HashSet<String>,
    behaviorally_scanned_functions: HashSet<String>,
    scanned_classes: HashSet<String>,
    behaviorally_scanned_classes: HashSet<String>,
    scanned_methods: HashSet<(String, String, bool)>,
    behaviorally_scanned_methods: HashSet<(String, String, bool)>,
    opaque_variables: HashSet<String>,
    all_variables_opaque: bool,
    behavioral_variable_methods: HashMap<String, HashSet<(String, bool)>>,
    /// Interface-required methods of behaviorally live classes that EIR must still emit.
    interface_required_methods: HashSet<(String, String, bool)>,
    /// Methods whose bodies survive structural pruning because live-class interfaces emit them.
    emission_required_methods: HashSet<(String, String, bool)>,
    /// Interface-required methods whose body edges were scanned without behavioral hazards.
    emission_scanned_methods: HashSet<(String, String, bool)>,
    /// Class initializer bodies scanned without marking the class behavioral.
    emission_scanned_classes: HashSet<String>,
    /// Functions called from emitted bodies whose own dependencies are scanned without
    /// marking them behavioral.
    emission_functions: HashSet<String>,
    /// Classes referenced by emitted bodies whose methods still need emission roots.
    emission_required_classes: HashSet<String>,
    /// Classes instantiated by emitted bodies, whose constructors and magic hooks emit too.
    emission_instantiated_classes: HashSet<String>,
    /// Method names referenced without a receiver from emitted bodies.
    emission_referenced_methods: HashSet<(String, bool)>,
    /// Extern functions called from emitted bodies, whose libraries stay linked.
    emission_externs: HashSet<String>,
    /// Classes whose get_class_vars probe preserves property/constant defaults.
    introspection_default_classes: HashSet<String>,
    /// Emitted-dependency functions whose body edges have already been scanned.
    emission_scanned_functions: HashSet<String>,
    internal_callable_methods: HashSet<(String, String, bool)>,
    checker_interface_methods: HashMap<String, HashSet<(String, bool)>>,
    checker_method_implementations: HashMap<(String, String, bool), String>,
    checker_methods_by_class: HashMap<String, HashMap<(String, bool), String>>,
    vtable_slots: HashSet<(String, String, bool)>,
    /// Injected prelude groups, rooted whole whenever a literal eval fragment runs except XML,
    /// whose forwarding builtins and parsed fragment supply explicit declaration edges. The
    /// interpreter conjures core classes without the fragment naming them, and the builtin
    /// method bodies the eval-only lowering surfaces materialize (`DateTimeZone::getLocation`
    /// calling the `elephc_tz_location` extern, `listIdentifiers` calling the list-id prelude
    /// function) reference prelude declarations no AST walk can see. The groups are only the
    /// preludes the program's text already caused to be injected, so this stays proportional.
    literal_eval_baseline: Vec<PreludeGroup>,
    /// Compiler-prelude declarations whose body hazards must not widen user declarations.
    prelude_functions: HashSet<String>,
    prelude_classes: HashSet<String>,
    prelude_methods: HashSet<(String, String, bool)>,
}

impl GraphState {
    /// Creates graph state with hazards found in executable roots.
    fn new(
        index: DeclarationIndex,
        hazards: Hazards,
        internal_callable_methods: HashSet<(String, String, bool)>,
        literal_eval_baseline: Vec<PreludeGroup>,
        check_result: &CheckResult,
        prelude_functions: HashSet<String>,
        prelude_classes: HashSet<String>,
        prelude_methods: HashSet<(String, String, bool)>,
    ) -> Self {
        let checker_interface_methods = check_result
            .interfaces
            .iter()
            .map(|(name, info)| {
                let methods = info
                    .methods
                    .keys()
                    .map(|method| (method.clone(), false))
                    .chain(
                        info.static_methods
                            .keys()
                            .map(|method| (method.clone(), true)),
                    )
                    .collect();
                (php_symbol_key(name), methods)
            })
            .collect();
        let checker_method_implementations: HashMap<(String, String, bool), String> = check_result
            .classes
            .iter()
            .flat_map(|(class, info)| {
                let class = php_symbol_key(class);
                info.method_impl_classes
                    .iter()
                    .map({
                        let class = class.clone();
                        move |(method, owner)| {
                            (
                                (class.clone(), php_symbol_key(method), false),
                                php_symbol_key(owner),
                            )
                        }
                    })
                    .chain(info.static_method_impl_classes.iter().map({
                        let class = class.clone();
                        move |(method, owner)| {
                            (
                                (class.clone(), php_symbol_key(method), true),
                                php_symbol_key(owner),
                            )
                        }
                    }))
            })
            .collect();
        let mut checker_methods_by_class: HashMap<String, HashMap<(String, bool), String>> = HashMap::new();
        for ((class, method, is_static), owner) in &checker_method_implementations {
            checker_methods_by_class.entry(class.clone()).or_default()
                .insert((method.clone(), *is_static), owner.clone());
        }
        let vtable_slots = check_result
            .classes
            .iter()
            .flat_map(|(class, info)| {
                let class = php_symbol_key(class);
                info.vtable_methods
                    .iter()
                    .map({
                        let class = class.clone();
                        move |method| (class.clone(), php_symbol_key(method), false)
                    })
                    .chain(info.static_vtable_methods.iter().map({
                        let class = class.clone();
                        move |method| (class.clone(), php_symbol_key(method), true)
                    }))
            })
            .collect();
        Self {
            index,
            reach: Reachability {
                hazards,
                ..Reachability::default()
            },
            behavioral: BehavioralReachability::default(),
            structural_referenced_methods: HashSet::new(),
            scoped_methods: HashSet::new(),
            behavioral_scoped_methods: HashSet::new(),
            instantiated_classes: HashSet::new(),
            scanned_functions: HashSet::new(),
            behaviorally_scanned_functions: HashSet::new(),
            scanned_classes: HashSet::new(),
            behaviorally_scanned_classes: HashSet::new(),
            scanned_methods: HashSet::new(),
            behaviorally_scanned_methods: HashSet::new(),
            opaque_variables: HashSet::new(),
            all_variables_opaque: false,
            behavioral_variable_methods: HashMap::new(),
            interface_required_methods: HashSet::new(),
            emission_required_methods: HashSet::new(),
            emission_scanned_methods: HashSet::new(),
            emission_scanned_classes: HashSet::new(),
            emission_functions: HashSet::new(),
            emission_required_classes: HashSet::new(),
            emission_instantiated_classes: HashSet::new(),
            emission_referenced_methods: HashSet::new(),
            emission_externs: HashSet::new(),
            emission_scanned_functions: HashSet::new(),
            introspection_default_classes: HashSet::new(),
            internal_callable_methods,
            checker_interface_methods,
            checker_method_implementations,
            checker_methods_by_class,
            vtable_slots,
            literal_eval_baseline,
            prelude_functions,
            prelude_classes,
            prelude_methods,
        }
    }

    /// Removes widening hazards from a compiler-prelude usage summary while leaving its
    /// concrete declaration references for ordinary edge propagation.
    fn scrub_prelude_hazards(
        functions: &HashSet<String>,
        classes: &HashSet<String>,
        methods: &HashSet<(String, String, bool)>,
        function: Option<&str>,
        class: Option<&str>,
        method: Option<&(String, String, bool)>,
        usage: &mut Usage,
    ) {
        let owned = function.is_some_and(|name| functions.contains(name))
            || class.is_some_and(|name| classes.contains(name))
            || method.is_some_and(|key| methods.contains(key) || classes.contains(&key.0));
        if owned {
            usage.hazards = Hazards::default();
        }
    }

    /// Marks every indexed declaration reachable for explicit eval force-keep.
    fn keep_everything(&mut self) {
        self.reach.functions.extend(self.index.functions.keys().cloned());
        self.reach.classes.extend(self.index.classes.keys().cloned());
        self.reach.classes.extend(self.index.packed_classes.iter().cloned());
        self.reach.classes.extend(self.index.extern_classes.iter().cloned());
        self.reach.externs.extend(self.index.externs.iter().cloned());
        self.behavioral
            .functions
            .extend(self.index.functions.keys().cloned());
        self.behavioral
            .externs
            .extend(self.index.externs.iter().cloned());
        self.behavioral
            .classes
            .extend(self.index.classes.keys().cloned());
        for (class, node) in &self.index.classes {
            for (method, is_static) in node.methods.keys() {
                let method = (class.clone(), method.clone(), *is_static);
                self.reach.methods.insert(method.clone());
                self.behavioral.methods.insert(method);
            }
        }
    }

    /// Applies dynamic hazard widening accumulated from executable and reachable bodies.
    fn apply_global_hazards(&mut self) {
        if self.reach.hazards.literal_eval {
            for group in &self.literal_eval_baseline {
                // XML eval calls have explicit fragment or builtin-helper edges. Keeping
                // its SAX callback bodies unconditionally introduces user-call hazards.
                // Retain the existing bridge-presence sentinel used by Magician; its
                // constructor/destructor edges do not pull in parser callback dispatch.
                if group.id == "xml" {
                    let sentinel = php_symbol_key("xml_parser_create");
                    self.reach.functions.insert(sentinel.clone());
                    self.behavioral.functions.insert(sentinel);
                    continue;
                }
                self.reach.functions.extend(group.functions.iter().cloned());
                self.reach.classes.extend(group.classes.iter().cloned());
                self.reach.methods.extend(group.methods.iter().cloned());
                self.reach.externs.extend(group.externs.iter().cloned());
                self.behavioral.functions.extend(group.functions.iter().cloned());
                self.behavioral.classes.extend(group.classes.iter().cloned());
                self.behavioral.methods.extend(group.methods.iter().cloned());
            }
            self.reach.externs.extend(self.index.externs.iter().cloned());
        }
        if self.reach.hazards.enumerates_functions {
            self.reach.functions.extend(self.index.functions.keys().cloned());
        }
        if self.reach.hazards.probe_dynamic_functions {
            self.reach.functions.extend(self.index.functions.keys().cloned());
        }
        if self.reach.hazards.probe_dynamic_classes {
            self.reach.classes.extend(self.index.classes.keys().cloned());
            self.reach.classes.extend(self.index.packed_classes.iter().cloned());
            self.reach.classes.extend(self.index.extern_classes.iter().cloned());
        }
        if self.reach.hazards.probe_dynamic_methods {
            self.reach.classes.extend(self.index.classes.keys().cloned());
            let classes: Vec<String> = self.index.classes.keys().cloned().collect();
            for class in classes {
                self.retain_methods_for_probe_class(&class);
            }
            let checker_keys: Vec<(String, String, bool)> =
                self.index.checker_methods.keys().cloned().collect();
            for (owner, method, is_static) in checker_keys {
                self.reach.methods.insert((owner, method.clone(), is_static));
                self.structural_referenced_methods
                    .insert((method, is_static));
            }
        }
        if self.reach.hazards.dynamic_function {
            self.reach.functions.extend(self.index.functions.keys().cloned());
            self.reach.externs.extend(self.index.externs.iter().cloned());
            self.behavioral
                .functions
                .extend(self.index.functions.keys().cloned());
            self.behavioral
                .externs
                .extend(self.index.externs.iter().cloned());
        }
        if self.reach.hazards.dynamic_class {
            self.reach.classes.extend(self.index.classes.keys().cloned());
            self.reach.classes.extend(self.index.packed_classes.iter().cloned());
            self.reach.classes.extend(self.index.extern_classes.iter().cloned());
            self.instantiated_classes
                .extend(self.index.classes.keys().cloned());
            self.behavioral
                .classes
                .extend(self.index.classes.keys().cloned());
            self.behavioral
                .instantiated_classes
                .extend(self.index.classes.keys().cloned());
        }
    }

    /// Repeats declaration-body scans until no keep-set grows.
    fn fixed_point(&mut self) {
        loop {
            let before = self.size();
            self.expand_function_variants();
            self.scan_new_functions();
            self.scan_new_classes();
            self.seed_live_methods();
            self.scan_new_methods();
            if self.size() == before {
                break;
            }
        }
    }

    /// Expands reachable public function variant groups to their concrete declarations.
    fn expand_function_variants(&mut self) {
        for (group, variants) in &self.index.function_variants {
            if self.reach.functions.contains(group) {
                self.reach.functions.extend(variants.iter().cloned());
                if self.behavioral.functions.contains(group) {
                    self.behavioral.functions.extend(variants.iter().cloned());
                }
            }
        }
    }

    /// Scans new free functions and rescans structural survivors upgraded to behavioral roots.
    fn scan_new_functions(&mut self) {
        let names: Vec<_> = self
            .reach
            .functions
            .iter()
            .filter(|name| {
                !self.scanned_functions.contains(*name)
                    || (self.behavioral.functions.contains(*name)
                        && !self.behaviorally_scanned_functions.contains(*name))
                    || (self.emission_functions.contains(*name)
                        && !self.behavioral.functions.contains(*name)
                        && !self.emission_scanned_functions.contains(*name))
            })
            .cloned()
            .collect();
        for name in names {
            let behavioral = self.behavioral.functions.contains(&name);
            let emission = !behavioral && self.emission_functions.contains(&name);
            let was_scanned = self.scanned_functions.contains(&name);
            let was_behavioral = self.behaviorally_scanned_functions.contains(&name);
            let was_emission = self.emission_scanned_functions.contains(&name);
            self.scanned_functions.insert(name.clone());
            if behavioral {
                self.behaviorally_scanned_functions.insert(name.clone());
            }
            if emission {
                self.emission_scanned_functions.insert(name.clone());
            }
            if let Some(indexed) = self.index.functions.get(&name).cloned() {
                let mut shell = indexed.shell;
                Self::scrub_prelude_hazards(
                    &self.prelude_functions,
                    &self.prelude_classes,
                    &self.prelude_methods,
                    Some(&name),
                    None,
                    None,
                    &mut shell,
                );
                if !was_scanned {
                    self.apply_usage(shell.clone(), behavioral, false);
                } else if behavioral && !was_behavioral {
                    self.apply_usage(shell, true, false);
                }
                if behavioral && (!was_scanned || !was_behavioral) {
                    let mut body = indexed.body;
                    Self::scrub_prelude_hazards(
                        &self.prelude_functions,
                        &self.prelude_classes,
                        &self.prelude_methods,
                        Some(&name),
                        None,
                        None,
                        &mut body,
                    );
                    self.apply_usage(body, true, false);
                } else if emission && !was_emission {
                    let mut body = indexed.body;
                    let nested = body.functions.clone();
                    Self::scrub_prelude_hazards(
                        &self.prelude_functions,
                        &self.prelude_classes,
                        &self.prelude_methods,
                        Some(&name),
                        None,
                        None,
                        &mut body,
                    );
                    self.apply_usage(body, false, true);
                    self.emission_functions.extend(nested);
                }
            }
        }
    }

    /// Scans class shells and rescans structural survivors upgraded to behavioral or emitted
    /// dependency roots, keeping initializer references alive for introspection/emission too.
    fn scan_new_classes(&mut self) {
        let names: Vec<_> = self
            .reach
            .classes
            .iter()
            .filter(|name| {
                let behavioral = self.behavioral.classes.contains(*name);
                let emission_body = !behavioral
                    && (self.emission_required_classes.contains(*name)
                        || self.emission_instantiated_classes.contains(*name)
                        || self.introspection_default_classes.contains(*name))
                    && !self.emission_scanned_classes.contains(*name);
                !self.scanned_classes.contains(*name)
                    || (behavioral && !self.behaviorally_scanned_classes.contains(*name))
                    || emission_body
            })
            .cloned()
            .collect();
        for name in names {
            let behavioral = self.behavioral.classes.contains(&name);
            let class_emission = self.emission_required_classes.contains(&name)
                || self.emission_instantiated_classes.contains(&name);
            let class_introspection = self.introspection_default_classes.contains(&name);
            let was_scanned = self.scanned_classes.contains(&name);
            let was_behavioral = self.behaviorally_scanned_classes.contains(&name);
            let was_emission_body = self.emission_scanned_classes.contains(&name);
            self.scanned_classes.insert(name.clone());
            if behavioral {
                self.behaviorally_scanned_classes.insert(name.clone());
            }
            let Some(node) = self.index.classes.get(&name).cloned() else {
                continue;
            };
            let mut class_usage = node.usage.clone();
            Self::scrub_prelude_hazards(
                &self.prelude_functions,
                &self.prelude_classes,
                &self.prelude_methods,
                None,
                Some(&name),
                None,
                &mut class_usage,
            );
            if !was_scanned {
                self.apply_usage(class_usage.clone(), behavioral, false);
            } else if behavioral && !was_behavioral {
                self.apply_usage(class_usage, true, false);
            }
            if behavioral && (!was_scanned || !was_behavioral) {
                let mut body_usage = node.body_usage.clone();
                Self::scrub_prelude_hazards(
                    &self.prelude_functions,
                    &self.prelude_classes,
                    &self.prelude_methods,
                    None,
                    Some(&name),
                    None,
                    &mut body_usage,
                );
                self.apply_usage(body_usage, true, false);
            } else if !behavioral
                && (class_emission || class_introspection)
                && !was_emission_body
            {
                let mut body_usage = node.body_usage.clone();
                Self::scrub_prelude_hazards(
                    &self.prelude_functions,
                    &self.prelude_classes,
                    &self.prelude_methods,
                    None,
                    Some(&name),
                    None,
                    &mut body_usage,
                );
                self.apply_usage(body_usage, false, true);
                self.emission_scanned_classes.insert(name.clone());
            }
            // A class kept for its defaults (introspection/emission) still materializes the
            // parent/trait declarations whose property and constant defaults it inherits, so the
            // dependency closure of those defaults has to stay alive too.
            if !behavioral && (class_emission || class_introspection) {
                let mut ancestors = Vec::new();
                if let Some(parent) = &node.parent {
                    ancestors.push(parent.clone());
                }
                ancestors.extend(node.traits.iter().cloned());
                for ancestor in ancestors {
                    let is_new = self.reach.classes.insert(ancestor.clone());
                    self.emission_required_classes.insert(ancestor.clone());
                    self.introspection_default_classes.insert(ancestor.clone());
                    if is_new {
                        if let Some(ancestor_node) = self.index.classes.get(&ancestor).cloned() {
                            let mut ancestor_body = ancestor_node.body_usage.clone();
                            Self::scrub_prelude_hazards(
                                &self.prelude_functions,
                                &self.prelude_classes,
                                &self.prelude_methods,
                                None,
                                Some(&ancestor),
                                None,
                                &mut ancestor_body,
                            );
                            self.apply_usage(ancestor_body, false, true);
                            self.emission_scanned_classes.insert(ancestor);
                        }
                    }
                }
            }
            if let Some(parent) = &node.parent {
                self.reach.classes.insert(parent.clone());
                if behavioral {
                    self.behavioral.classes.insert(parent.clone());
                }
            }
            self.reach.classes.extend(node.interfaces.iter().cloned());
            self.reach.classes.extend(node.traits.iter().cloned());
            let class_behavioral = self.behavioral.classes.contains(&name)
                || self.behavioral.instantiated_classes.contains(&name);
            let class_emission = self.emission_required_classes.contains(&name)
                || self.emission_instantiated_classes.contains(&name);
            let interface_contract_live = class_behavioral || class_emission;
            if matches!(node.kind, ClassKind::Interface) {
                self.reference_all_declared_methods(&node);
            }
            for interface in &node.interfaces {
                if let Some(contract) = self.index.classes.get(interface).cloned() {
                    self.reference_all_declared_methods(&contract);
                    if interface_contract_live {
                        for (method, is_static) in contract.methods.keys() {
                            self.interface_required_methods.insert((
                                name.clone(),
                                method.clone(),
                                *is_static,
                            ));
                        }
                    }
                } else if let Some(methods) = self.checker_interface_methods.get(interface).cloned() {
                    for (method, is_static) in methods {
                        self.structural_referenced_methods.insert((method.clone(), is_static));
                        if interface_contract_live {
                            self.interface_required_methods.insert((
                                name.clone(),
                                method,
                                is_static,
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Seeds methods on live classes from direct names, hazards, magic hooks, and contracts.
    fn seed_live_methods(&mut self) {
        self.seed_instantiated_magic_methods();
        let live_classes: Vec<_> = self.reach.classes.iter().cloned().collect();
        for class in live_classes {
            let Some(node) = self.index.classes.get(&class) else {
                continue;
            };
            let class_behavioral = self.behavioral.classes.contains(&class)
                || self.behavioral.instantiated_classes.contains(&class);
            let class_emission = self.emission_required_classes.contains(&class)
                || self.emission_instantiated_classes.contains(&class);
            let operators = elephc_builtin_contract::lookup_class(&class)
                .and_then(|contract| contract.operators);
            let has_runtime_owned_parent = node
                .parent
                .as_ref()
                .is_some_and(|parent| !self.index.classes.contains_key(parent));
            for (method, is_static) in node.methods.keys() {
                let key = (class.clone(), method.clone(), *is_static);
                let reference = (method.clone(), *is_static);
                let interface_required = (class_behavioral || class_emission)
                    && self.interface_required_methods.contains(&key);
                let emission = class_emission
                    && (self.emission_referenced_methods.contains(&reference)
                        || self.emission_required_methods.contains(&key));
                let behavioral = class_behavioral && (self.reach.hazards.dynamic_method
                    || has_runtime_owned_parent
                    || operators.is_some_and(|operators| {
                        if *is_static {
                            operators.arithmetic.iter().any(|(_, adapter)| *adapter == method)
                                || operators.bitwise.iter().any(|(_, adapter)| *adapter == method)
                                || operators.shift.iter().any(|(_, adapter)| *adapter == method)
                                || operators.compare == Some(method.as_str())
                        } else { operators.boolean == Some(method.as_str()) || operators.json == Some(method.as_str())
                            || operators.bit_not == Some(method.as_str())
                            || operators.native_clone == Some(method.as_str())
                            || operators.properties.iter().any(|(_, adapter)| *adapter == method)
                            || operators.dimensions.iter().any(|(_, adapter)| *adapter == method)
                            || operators.native_casts.iter().any(|(_, adapter)| *adapter == method)
                            || operators.casts.is_some_and(|casts| {
                                [casts.to_int, casts.to_float, casts.to_number, casts.to_bool]
                                    .into_iter().flatten().any(|adapter| adapter == method)
                            }) }
                    })
                    || matches!(method.as_str(), "__call" | "__callstatic")
                    || self.behavioral.referenced_methods.contains(&reference)
                );
                if behavioral {
                    self.reach.methods.insert(key.clone());
                    self.behavioral.methods.insert(key.clone());
                    if interface_required || emission {
                        self.emission_required_methods.insert(key);
                    }
                } else if interface_required || emission {
                    self.reach.methods.insert(key.clone());
                    self.emission_required_methods.insert(key);
                } else if has_runtime_owned_parent
                    || self.structural_referenced_methods.contains(&reference)
                {
                    // A structurally retained class whose parent is checker-owned still
                    // needs every inherited vtable slot kept: pruning drops the parent
                    // methods it does not share and shifts the remaining slot numbers.
                    self.reach.methods.insert(key);
                }
            }
        }
        self.seed_vtable_slot_families();
        self.seed_explicit_method_implementations();
        self.seed_inherited_implementations();
    }

    /// Keeps shared virtual slots on every live class in a lineage once any occupant survives.
    fn seed_vtable_slot_families(&mut self) {
        // The declaration hierarchy is fixed during this pass. Build each live
        // class's lineage once instead of walking it for every occupied method.
        let mut descendants: HashMap<String, Vec<String>> = HashMap::new();
        for class in &self.reach.classes {
            let mut current = Some(class.clone());
            let mut seen = HashSet::new();
            while let Some(ancestor) = current {
                if !seen.insert(ancestor.clone()) {
                    break;
                }
                descendants.entry(ancestor.clone()).or_default().push(class.clone());
                current = self.index.classes.get(&ancestor).and_then(|node| node.parent.clone());
            }
        }

        // Every occupant of a shared slot induces the same lineage edges.
        // A behavioral occupant makes the whole family behavioral.
        let mut families: HashMap<(String, String, bool), bool> = HashMap::new();
        for (class, method, is_static) in &self.reach.methods {
            if !self.has_vtable_slot(class, method, *is_static) {
                continue;
            }
            let root = self.vtable_lineage_root(class, method, *is_static);
            let behavioral = self.behavioral.methods.contains(&(
                class.clone(), method.clone(), *is_static,
            ));
            *families.entry((root, method.clone(), *is_static)).or_default() |= behavioral;
        }

        for ((root, method, is_static), behavioral) in families {
            for candidate in descendants.get(&root).into_iter().flatten() {
                if !self.has_vtable_slot(candidate, &method, is_static) {
                    continue;
                }
                let visible_method = (candidate.clone(), method.clone(), is_static);
                self.reach.methods.insert(visible_method.clone());
                if behavioral {
                    self.behavioral.methods.insert(visible_method);
                }
            }
        }
    }

    /// Resolves class-qualified method edges to the checker-selected implementation body.
    fn seed_explicit_method_implementations(&mut self) {
        let methods: Vec<_> = self.reach.methods.iter().cloned().collect();
        for (class, method, is_static) in methods {
            let visible_method = (class.clone(), method.clone(), is_static);
            let behavioral = self.behavioral.methods.contains(&visible_method);
            let owner = self
                .checker_method_implementations
                .get(&visible_method)
                .cloned()
                .or_else(|| {
                    let mut current = Some(class.clone());
                    let mut seen = HashSet::new();
                    while let Some(candidate) = current {
                        if !seen.insert(candidate.clone()) {
                            return None;
                        }
                        let node = self.index.classes.get(&candidate)?;
                        if node.methods.contains_key(&(method.clone(), is_static)) {
                            return Some(candidate);
                        }
                        current = node.parent.clone();
                    }
                    None
                });
            let Some(owner) = owner else {
                continue;
            };
            let owner_method = (owner.clone(), method.clone(), is_static);
            self.reach.methods.insert(owner_method.clone());
            if behavioral {
                self.behavioral.methods.insert(owner_method.clone());
                // The visible (class, method) edge is behavioral, but the implementation lives
                // on the owner: when a user overrides a trait method, the trait body is not the
                // executed implementation and must not be kept live by this edge.
                if owner != class {
                    self.behavioral.methods.remove(&visible_method);
                }
            }
            if self.emission_required_methods.contains(&visible_method) {
                self.emission_required_methods.insert(owner_method);
            }
        }
    }

    /// Keeps the first concrete implementation of each implicit magic hook on instantiated classes.
    fn seed_instantiated_magic_methods(&mut self) {
        let instantiated: Vec<_> = self.instantiated_classes.iter().cloned().collect();
        for class in instantiated {
            let behavioral = self.behavioral.instantiated_classes.contains(&class);
            let emission = self.emission_instantiated_classes.contains(&class);
            let checker_magic: Vec<_> = self.checker_methods_by_class.get(&class)
                .into_iter().flatten()
                .filter(|((method, _), owner)| {
                    !is_synthetic_datetime_debug_info(owner, method)
                })
                .filter_map(|((method, is_static), owner)| {
                    is_magic_method(method).then(|| (
                        (class.clone(), method.clone(), *is_static),
                        (owner.clone(), method.clone(), *is_static),
                    ))
                }).collect();
            for (visible_method, owner_method) in checker_magic {
                self.reach.methods.insert(visible_method.clone());
                self.reach.methods.insert(owner_method.clone());
                if behavioral {
                    self.behavioral.methods.insert(visible_method.clone());
                    self.behavioral.methods.insert(owner_method.clone());
                }
                if emission {
                    self.emission_required_methods.insert(visible_method);
                    self.emission_required_methods.insert(owner_method);
                }
            }
            let mut current = Some(class.clone());
            let mut seen_classes = HashSet::new();
            let mut found_methods = HashSet::new();
            while let Some(owner) = current {
                if !seen_classes.insert(owner.clone()) {
                    break;
                }
                let Some(node) = self.index.classes.get(&owner) else {
                    break;
                };
                for (method, is_static) in node.methods.keys() {
                    if is_magic_method(method)
                        && !is_synthetic_datetime_debug_info(&owner, method)
                        && found_methods.insert(method.clone())
                    {
                        let owner_method = (owner.clone(), method.clone(), *is_static);
                        let visible_method = (class.clone(), method.clone(), *is_static);
                        self.reach.methods.insert(owner_method.clone());
                        self.reach.methods.insert(visible_method.clone());
                        if behavioral {
                            self.behavioral.methods.insert(owner_method.clone());
                            self.behavioral.methods.insert(visible_method.clone());
                        }
                        if emission {
                            self.emission_required_methods.insert(owner_method);
                            self.emission_required_methods.insert(visible_method);
                        }
                    }
                }
                current = node.parent.clone();
            }
        }
    }

    /// Keeps parent implementations and descendant vtable entries for every referenced method.
    fn seed_inherited_implementations(&mut self) {
        let live_classes: Vec<_> = self.reach.classes.iter().cloned().collect();
        for class in live_classes {
            // Checker-selected owners take priority over source ancestry fallback.
            let mut implementations = self.checker_methods_by_class.get(&class)
                .cloned().unwrap_or_default();
            let mut current = Some(class.clone());
            let mut seen = HashSet::new();
            while let Some(owner) = current {
                if !seen.insert(owner.clone()) { break; }
                let Some(node) = self.index.classes.get(&owner) else { break; };
                for (method, is_static) in node.methods.keys() {
                    implementations.entry((method.clone(), *is_static))
                        .or_insert_with(|| owner.clone());
                }
                current = node.parent.clone();
            }
            // Query only methods available on this class, rather than every name
            // referenced anywhere in the program for every live class.
            let class_behavioral = self.behavioral.classes.contains(&class)
                || self.behavioral.instantiated_classes.contains(&class);
            let class_emission = self.emission_required_classes.contains(&class)
                || self.emission_instantiated_classes.contains(&class);
            for ((method, is_static), owner) in implementations {
                let reference = (method.clone(), is_static);
                let interface_required = (class_behavioral || class_emission)
                    && self.interface_required_methods.contains(&(
                        class.clone(),
                        method.clone(),
                        is_static,
                    ));
                let behavioral = class_behavioral
                    && self.behavioral.referenced_methods.contains(&reference);
                let eager = interface_required
                    || self.emission_required_methods.contains(&(
                        class.clone(),
                        method.clone(),
                        is_static,
                    ));
                let structural = self.structural_referenced_methods.contains(&reference);
                if !behavioral && !eager && !structural {
                    continue;
                }
                let owner_method = (owner, method.clone(), is_static);
                let visible_method = (class.clone(), method, is_static);
                self.reach.methods.insert(owner_method.clone());
                self.reach.methods.insert(visible_method.clone());
                if behavioral {
                    self.behavioral.methods.insert(owner_method.clone());
                    self.behavioral.methods.insert(visible_method.clone());
                }
                if eager {
                    self.emission_required_methods.insert(owner_method);
                    self.emission_required_methods.insert(visible_method);
                }
            }
        }
    }

    /// Scans new methods and rescans structural survivors upgraded to behavioral roots.
    fn scan_new_methods(&mut self) {
        let methods: Vec<_> = self
            .reach
            .methods
            .iter()
            .filter(|method| {
                let key = *method;
                !self.scanned_methods.contains(key)
                    || (self.behavioral.methods.contains(key)
                        && !self.behaviorally_scanned_methods.contains(key))
                    || (self.emission_required_methods.contains(key)
                        && !self.behavioral.methods.contains(key)
                        && !self.emission_scanned_methods.contains(key))
            })
            .cloned()
            .collect();
        for (class, method, is_static) in methods {
            let key = (class.clone(), method.clone(), is_static);
            let behavioral = self.behavioral.methods.contains(&key);
            let emission_required = self.emission_required_methods.contains(&key);
            let was_scanned = self.scanned_methods.contains(&key);
            let was_behavioral = self.behaviorally_scanned_methods.contains(&key);
            let was_emission = self.emission_scanned_methods.contains(&key);
            self.scanned_methods.insert(key.clone());
            if behavioral {
                self.behaviorally_scanned_methods.insert(key.clone());
            }
            if emission_required && !behavioral {
                self.emission_scanned_methods.insert(key.clone());
            }
            let indexed = self
                .index
                .classes
                .get(&class)
                .and_then(|node| node.methods.get(&(method.clone(), is_static)))
                .cloned()
                .or_else(|| {
                    self.index
                        .checker_methods
                        .get(&(class.clone(), method.clone(), is_static))
                        .cloned()
                });
            let Some(indexed) = indexed else { continue; };
            let mut shell = indexed.shell;
            Self::scrub_prelude_hazards(
                &self.prelude_functions,
                &self.prelude_classes,
                &self.prelude_methods,
                None,
                Some(&class),
                Some(&key),
                &mut shell,
            );
            if !was_scanned {
                self.apply_usage(shell.clone(), behavioral, false);
            } else if behavioral && !was_behavioral {
                self.apply_usage(shell, true, false);
            }
            if behavioral && (!was_scanned || !was_behavioral) {
                let mut body = indexed.body;
                if self.internal_callable_methods.contains(&key) {
                    body.hazards.dynamic_function = false;
                    body.hazards.dynamic_method = false;
                    body.hazards.probe_dynamic_functions = false;
                    body.hazards.probe_dynamic_classes = false;
                    body.hazards.probe_dynamic_methods = false;
                }
                Self::scrub_prelude_hazards(
                    &self.prelude_functions,
                    &self.prelude_classes,
                    &self.prelude_methods,
                    None,
                    Some(&class),
                    Some(&key),
                    &mut body,
                );
                self.apply_usage(body, true, false);
            } else if !behavioral && emission_required && !was_emission {
                let mut body = indexed.body;
                let nested = body.functions.clone();
                Self::scrub_prelude_hazards(
                    &self.prelude_functions,
                    &self.prelude_classes,
                    &self.prelude_methods,
                    None,
                    Some(&class),
                    Some(&key),
                    &mut body,
                );
                self.apply_usage(body, false, true);
                self.emission_functions.extend(nested);
            }
        }
    }

    /// Adds interface methods as structural roots until an executable edge reaches them.
    fn reference_all_declared_methods(&mut self, node: &ClassNode) {
        self.structural_referenced_methods
            .extend(node.methods.keys().cloned());
    }

    /// Retains every method of one class as a structural shell for a dynamic method probe.
    fn retain_methods_for_probe_class(&mut self, class: &str) {
        self.reach.classes.insert(class.to_string());
        let methods: Vec<(String, bool)> = self
            .index
            .classes
            .get(class)
            .map(|node| node.methods.keys().cloned().collect())
            .unwrap_or_default();
        for (method, is_static) in methods {
            self.reach
                .methods
                .insert((class.to_string(), method.clone(), is_static));
            self.structural_referenced_methods
                .insert((method, is_static));
        }
        let checker_methods: Vec<(String, String, bool)> = self
            .index
            .checker_methods
            .keys()
            .filter(|(owner, _, _)| owner == class)
            .cloned()
            .collect();
        for (owner, method, is_static) in checker_methods {
            self.reach.methods.insert((owner, method.clone(), is_static));
            self.structural_referenced_methods
                .insert((method, is_static));
        }
    }

    /// Applies one usage summary, propagating hazards only from behaviorally reachable bodies
    /// and carrying non-behavioral emitted-body dependencies into the emission sets.
    fn apply_usage(&mut self, usage: Usage, behavioral: bool, emission: bool) {
        for root in &usage.instantiated_subclass_roots {
            self.keep_instantiable_subclasses(root, behavioral);
        }
        for class in &usage.fragment_classes {
            self.keep_class_whole(class);
        }
        if behavioral {
            self.reach.hazards.enumerates_functions |= usage.hazards.enumerates_functions;
            self.reach.hazards.dynamic_function |= usage.hazards.dynamic_function;
            self.reach.hazards.dynamic_method |= usage.hazards.dynamic_method;
            self.reach.hazards.dynamic_class |= usage.hazards.dynamic_class;
            self.reach.hazards.literal_eval |= usage.hazards.literal_eval;
            self.reach.hazards.probe_dynamic_functions |= usage.hazards.probe_dynamic_functions;
            self.reach.hazards.probe_dynamic_classes |= usage.hazards.probe_dynamic_classes;
            self.reach.hazards.probe_dynamic_methods |= usage.hazards.probe_dynamic_methods;
            self.behavioral
                .functions
                .extend(usage.functions.iter().cloned());
            self.behavioral
                .classes
                .extend(usage.classes.iter().cloned());
            self.behavioral
                .instantiated_classes
                .extend(usage.instantiated_classes.iter().cloned());
            self.opaque_variables
                .extend(usage.global_aliases.iter().cloned());
            self.all_variables_opaque |= usage.dynamic_global_alias;
            for (variable, methods) in &usage.variable_methods {
                self.behavioral_variable_methods
                    .entry(variable.clone())
                    .or_default()
                    .extend(methods.iter().cloned());
            }
            self.promote_opaque_variable_methods();
        }
        if behavioral {
            self.behavioral.externs.extend(
                usage
                    .externs
                    .iter()
                    .filter(|name| usage.functions.contains(*name))
                    .cloned(),
            );
        }
        if emission {
            self.emission_externs.extend(
                usage
                    .externs
                    .iter()
                    .filter(|name| usage.functions.contains(*name))
                    .cloned(),
            );
            self.emission_functions.extend(usage.functions.iter().cloned());
            self.emission_required_classes
                .extend(usage.classes.iter().cloned());
            self.emission_required_classes
                .extend(usage.instantiated_classes.iter().cloned());
        }
        self.reach.functions.extend(usage.functions);
        self.reach.functions.extend(usage.declaration_only_functions);
        self.reach.classes.extend(usage.classes);
        self.reach.classes.extend(usage.declaration_only_classes);
        self.reach
            .classes
            .extend(usage.introspection_default_classes.iter().cloned());
        self.introspection_default_classes
            .extend(usage.introspection_default_classes.iter().cloned());
        if usage.introspection_default_all_classes {
            let classes: Vec<String> = self.index.classes.keys().cloned().collect();
            self.reach.classes.extend(classes.iter().cloned());
            self.introspection_default_classes.extend(classes);
        }
        self.reach.externs.extend(usage.externs);
        for (class, method, is_static) in usage.declaration_only_methods {
            self.reach.classes.insert(class.clone());
            self.reach.methods.insert((class, method.clone(), is_static));
            self.structural_referenced_methods.insert((method, is_static));
        }
        self.structural_referenced_methods
            .extend(usage.declaration_only_wildcard_methods);
        let probe_method_classes: Vec<String> = usage.probe_method_classes.iter().cloned().collect();
        let all_classes: Vec<String> = self.index.classes.keys().cloned().collect();
        for class in probe_method_classes {
            self.retain_methods_for_probe_class(&class);
            let class_key = php_symbol_key(&class);
            for ancestor in &all_classes {
                if self.class_matches_probe_root(&class_key, ancestor) {
                    self.retain_methods_for_probe_class(ancestor);
                }
            }
        }
        let probe_roots: Vec<String> = usage
            .probe_method_subclass_roots
            .iter()
            .cloned()
            .collect();
        for root in probe_roots {
            let root_key = php_symbol_key(&root);
            for class in &all_classes {
                if self.class_matches_probe_root(class, &root_key)
                    || self.class_matches_probe_root(&root_key, class)
                {
                    self.retain_methods_for_probe_class(class);
                }
            }
        }
        self.instantiated_classes
            .extend(usage.instantiated_classes.iter().cloned());
        if emission {
            self.emission_instantiated_classes
                .extend(usage.instantiated_classes.iter().cloned());
        }
        for (class, method, is_static) in usage.methods {
            self.reach.classes.insert(class.clone());
            let key = (class.clone(), method.clone(), is_static);
            self.reach.methods.insert(key.clone());
            if behavioral {
                self.behavioral.classes.insert(class);
                self.behavioral.methods.insert(key);
                self.behavioral
                    .referenced_methods
                    .insert((method.clone(), is_static));
            } else {
                self.structural_referenced_methods
                    .insert((method.clone(), is_static));
                if emission {
                    self.emission_required_classes.insert(class);
                    self.emission_required_methods.insert(key);
                }
            }
        }
        for (class, method, is_static) in usage.scoped_methods {
            self.reach.classes.insert(class.clone());
            let key = (class.clone(), method, is_static);
            self.reach.methods.insert(key.clone());
            self.scoped_methods.insert(key.clone());
            if behavioral {
                self.behavioral.classes.insert(class);
                self.behavioral.methods.insert(key.clone());
                self.behavioral_scoped_methods.insert(key);
            } else if emission {
                self.emission_required_classes.insert(class);
                self.emission_required_methods.insert(key);
            }
        }
        if behavioral {
            self.behavioral
                .referenced_methods
                .extend(usage.wildcard_methods);
        } else {
            self.structural_referenced_methods
                .extend(usage.wildcard_methods.clone());
            if emission {
                self.emission_referenced_methods.extend(usage.wildcard_methods);
            }
        }
        self.apply_global_hazards();
    }

    /// Retains a class a literal eval fragment names, with its ancestors and every method of
    /// each, as live and instantiated. The interpreter reads such a class from runtime
    /// metadata: it inherits constructors, destructors and clone hooks from it, checks its
    /// abstract and final methods when a fragment subclasses it, reads and writes its static
    /// properties, and refuses to redeclare it, none of which an AST member reference records.
    fn keep_class_whole(&mut self, class: &str) {
        let mut current = Some(php_symbol_key(class));
        let mut seen = HashSet::new();
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            let Some(node) = self.index.classes.get(&name) else {
                break;
            };
            self.reach.classes.insert(name.clone());
            self.behavioral.classes.insert(name.clone());
            self.instantiated_classes.insert(name.clone());
            self.behavioral.instantiated_classes.insert(name.clone());
            for (method, is_static) in node.methods.keys() {
                let key = (name.clone(), method.clone(), *is_static);
                self.reach.methods.insert(key.clone());
                self.behavioral.methods.insert(key);
            }
            for interface in node.interfaces.iter().chain(node.traits.iter()) {
                let key = php_symbol_key(interface);
                self.reach.classes.insert(key.clone());
                self.behavioral.classes.insert(key);
            }
            current = node.parent.as_deref().map(php_symbol_key);
        }
    }

    /// Retains every indexed class that is equal to or descends from one runtime-selected base.
    fn keep_instantiable_subclasses(&mut self, root: &str, behavioral: bool) {
        let root = php_symbol_key(root);
        let classes: Vec<_> = self
            .index
            .classes
            .keys()
            .filter(|class| self.class_is_or_descends_from(class, &root))
            .cloned()
            .collect();
        self.reach.classes.extend(classes.iter().cloned());
        self.instantiated_classes.extend(classes.iter().cloned());
        if behavioral {
            self.behavioral.classes.extend(classes.iter().cloned());
            self.behavioral.instantiated_classes.extend(classes);
        }
    }

    /// Returns whether the checker assigned a virtual slot for this visible method.
    fn has_vtable_slot(&self, class: &str, method: &str, is_static: bool) -> bool {
        self.vtable_slots
            .contains(&(class.to_string(), method.to_string(), is_static))
    }

    /// Returns the oldest ancestor that still occupies the same virtual slot.
    fn vtable_lineage_root(&self, class: &str, method: &str, is_static: bool) -> String {
        let mut current = class.to_string();
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(current.clone()) {
                return current;
            }
            let Some(parent) = self
                .index
                .classes
                .get(&current)
                .and_then(|node| node.parent.clone())
            else {
                return current;
            };
            if !self.has_vtable_slot(&parent, method, is_static) {
                return current;
            }
            current = parent;
        }
    }

    /// Returns whether one indexed class is the named root or inherits from it.
    fn class_is_or_descends_from(&self, class: &str, root: &str) -> bool {
        let mut current = Some(class.to_string());
        let mut seen = HashSet::new();
        while let Some(candidate) = current {
            if !seen.insert(candidate.clone()) {
                return false;
            }
            if candidate == root {
                return true;
            }
            current = self
                .index
                .classes
                .get(&candidate)
                .and_then(|node| node.parent.clone());
        }
        false
    }

    /// Returns whether `class` is, descends from, or implements `root`.
    fn class_matches_probe_root(&self, class: &str, root: &str) -> bool {
        let mut stack = vec![class.to_string()];
        let mut seen = HashSet::new();
        while let Some(candidate) = stack.pop() {
            if !seen.insert(candidate.clone()) {
                continue;
            }
            if candidate == root {
                return true;
            }
            let Some(node) = self.index.classes.get(&candidate) else {
                continue;
            };
            if let Some(parent) = &node.parent {
                stack.push(parent.clone());
            }
            stack.extend(node.interfaces.iter().cloned());
        }
        false
    }

    /// Turns method calls on interprocedurally aliased variable names into wildcard edges.
    fn promote_opaque_variable_methods(&mut self) {
        if self.all_variables_opaque {
            self.behavioral.referenced_methods.extend(
                self.behavioral_variable_methods
                    .values()
                    .flatten()
                    .cloned(),
            );
            return;
        }
        for variable in &self.opaque_variables {
            if let Some(methods) = self.behavioral_variable_methods.get(variable) {
                self.behavioral
                    .referenced_methods
                    .extend(methods.iter().cloned());
            }
        }
    }

    /// Returns the total cardinality used to detect fixed-point convergence.
    fn size(&self) -> usize {
        self.reach.functions.len()
            + self.reach.classes.len()
            + self.reach.methods.len()
            + self.reach.externs.len()
            + self.behavioral.functions.len()
            + self.behavioral.classes.len()
            + self.behavioral.methods.len()
            + self.behavioral.referenced_methods.len()
            + self.behavioral.instantiated_classes.len()
            + self.emission_required_methods.len()
            + self.emission_functions.len()
            + self.emission_required_classes.len()
            + self.emission_instantiated_classes.len()
            + self.emission_referenced_methods.len()
            + self.emission_externs.len()
            + self.introspection_default_classes.len()
            + self.structural_referenced_methods.len()
            + self.scoped_methods.len()
            + self.behavioral_scoped_methods.len()
            + self.instantiated_classes.len()
            + self.opaque_variables.len()
            + usize::from(self.all_variables_opaque)
            + self
                .behavioral_variable_methods
                .values()
                .map(HashSet::len)
                .sum::<usize>()
            + usize::from(self.reach.hazards.dynamic_function)
            + usize::from(self.reach.hazards.enumerates_functions)
            + usize::from(self.reach.hazards.dynamic_method)
            + usize::from(self.reach.hazards.dynamic_class)
            + usize::from(self.reach.hazards.literal_eval)
            + usize::from(self.reach.hazards.probe_dynamic_functions)
            + usize::from(self.reach.hazards.probe_dynamic_classes)
            + usize::from(self.reach.hazards.probe_dynamic_methods)
    }
}

/// Returns whether this is DateTime's compiler-injected `__debugInfo` projection.
///
/// The projection is called through `_class_debuginfo_ptrs`, whose EIR lowering is forced
/// independently of AST reachability. Seeding it as a magic hook here only perturbs the
/// fixed-point order and pulls unrelated prelude bodies (PDO's iterator graph) into the
/// behavioral set.
fn is_synthetic_datetime_debug_info(owner: &str, method: &str) -> bool {
    matches!(
        php_symbol_key(owner).as_str(),
        "datetime" | "datetimeimmutable"
    ) && php_symbol_key(method) == "__debuginfo"
}

/// Returns whether an instantiated class must retain the declared PHP magic method.
///
/// Property HOOK accessors count. The parser compiles `set { … }` into `__propset_<p>` and
/// `get { … }` into `__propget_<p>`, and the only thing that used to mark one reachable was a
/// literal `$obj->p = …` statement somewhere in the source. Every other route to the same hook
/// PHP 8.5's `clone($obj, ["p" => …])` above all, whose write is synthesized after this pass
/// runs, found the accessor pruned and silently wrote the BACKING SLOT instead, skipping the
/// hook body entirely. An instantiated class keeps its own hooks.
fn is_magic_method(method: &str) -> bool {
    if method.starts_with("__propget_") || method.starts_with("__propset_") {
        return true;
    }
    matches!(
        method,
        "__construct"
            | "__destruct"
            | "__clone"
            | "__tostring"
            | "__get"
            | "__set"
            | "__isset"
            | "__unset"
            | "__invoke"
            | "__serialize"
            | "__unserialize"
            | "serialize"
            | "unserialize"
            | "__sleep"
            | "__wakeup"
            | "__debuginfo"
            // A hosted extension wrapper's dump method, reached only through `_class_debuginfo_ptrs`.
            | "__elephcdebuginfo"
            | "__set_state"
            | "__call"
            | "__callstatic"
    )
}

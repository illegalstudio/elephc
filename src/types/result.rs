//! Purpose:
//! Defines the aggregate result returned by type checking to the pipeline.
//! Carries type environments, declarations, class metadata, warnings, FFI data, and required libraries forward.
//!
//! Called from:
//! - `crate::types::check()`
//! - `crate::pipeline::compile()`
//!
//! Key details:
//! - Fields are consumed by optimizer, codegen, and linker setup; keep additions explicit and phase-owned.

use std::collections::{HashMap, HashSet};

use crate::codegen::platform::Target;
use crate::errors::{CompileError, CompileWarning};
use crate::parser::ast::Program;
use crate::span::Span;

use super::{
    checker, AttrArgEntry, ClassInfo, EnumInfo, ExternClassInfo, ExternFunctionSig, FunctionSig,
    InterfaceInfo, PackedClassInfo, PhpType, ReturnAliasSummaries, TypeEnv,
};

/// Typed scalar packed locals whose storage may become a hash at run time, and the whole-value
/// reads the checker typed as boxed `array<mixed>` because of it.
///
/// A write whose integer key cannot be bounded keeps such a local typed (`array<int>`) instead of
/// widening every slot to `mixed`; codegen promotes the storage to a hash only when a key really
/// skips a slot. Element operations dispatch on the heap kind, so only whole-value reads (passing,
/// returning, copying, iterating the array) need the `array<mixed>` view that every boxed-array
/// consumer already accepts in either storage kind.
#[derive(Debug, Clone, Default)]
pub struct PromotableArrays {
    /// `(function-like scope, local name)` of every promotable local.
    pub locals: HashSet<(String, String)>,
    /// `(function-like scope, read span, local name)` of every whole-value read lowered through
    /// the kind-aware `ArrayToMixed` view.
    pub value_reads: HashSet<(String, Span, String)>,
    /// `(function-like scope, call span)` of every call to a function returning a promotable
    /// `array<int>` whose result is used as a whole value, lowered through the same view.
    pub call_views: HashSet<(String, Span)>,
    /// `(function-like scope, span)` of every promotable value a sink takes raw. They win over a
    /// view recorded for the same span by an earlier checker visit.
    pub raw_sites: HashSet<(String, Span)>,
}

/// What the checker proved about the locals one loop carries around its back edge.
#[derive(Debug, Clone, Default)]
pub struct LoopStorageContract {
    /// Fixed-point representations, materialized before the loop is entered.
    pub types: TypeEnv,
    /// Locals some store in the loop may set to `null` (a `?T` call result or property, a
    /// `mixed` value, the literal), judged by the stored value's type where it is checked, so
    /// a value a guard proved non-null does not count.
    pub null_stores: HashSet<String>,
}

/// Loop storage contracts keyed by `(function-like scope, loop span)`.
pub(crate) type LoopStorageTypes = HashMap<(String, Span), LoopStorageContract>;

/// Value reads keyed by body scope, source span and local name; visits join conservatively.
pub(crate) type LocalValueReadTypes = HashMap<(String, Span, String), PhpType>;

/// The types the checker proved for values that become container elements.
///
/// EIR keeps a hash `foreach` binding, a guard-narrowed `mixed` local and a branch merge as
/// boxed cells, so the operand's storage alone cannot tell lowering which payload the
/// checker's container type promises. The key is the body scope, the span of the value and
/// the local the value reads directly, `None` for a branch merge. The local is part of the
/// key because a synthesized node can share its span with its first operand. The value is
/// `int`, `float`, `bool`, `string` or a loop binding's concrete array or hash; conflicting
/// visits hold `None`.
pub(crate) type ElementValueViews = HashMap<(String, Span, Option<String>), Option<PhpType>>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// Describes a statically-known access violation that PHP raises as a catchable
/// exception at runtime instead of a compile-time rejection.
pub struct ThrowAccessInfo {
    /// Source span of the offending call/assignment, used as the lookup key.
    pub span: Span,
    /// The kind of violation, selecting the PHP error message template.
    pub kind: ThrowAccessKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// Categorizes statically-decided access violations lowered to runtime exception throws.
pub enum ThrowAccessKind {
    /// A private/protected method call from an inaccessible scope.
    PrivateMethod {
        /// Visibility label (`private` or `protected`).
        visibility: String,
        /// Class holding the method (e.g. `C`).
        class_name: String,
        /// Method name without the trailing parentheses (e.g. `secret`).
        method: String,
    },
    /// A private/protected constructor call from an inaccessible scope.
    PrivateConstructor {
        /// Visibility label (`private` or `protected`).
        visibility: String,
        /// Class declaring the constructor (e.g. `C`).
        class_name: String,
    },
    /// A call to a method PHP does not expose to user code even though the class declares
    /// a compiler-owned implementation of it (the internal URI classes' destructor).
    UndefinedMethod {
        /// Class holding the method (e.g. `Uri\\Rfc3986\\Uri`).
        class_name: String,
        /// Method name without the trailing parentheses (e.g. `__destruct`).
        method: String,
    },
    /// A readonly write requiring a runtime initialization check.
    ReadonlyProperty {
        /// Class holding the property (e.g. `Box`).
        class_name: String,
        /// Property name without the leading `$` (e.g. `x`).
        property: String,
        /// The setter-access Error for first initialization, or `None` when it is allowed.
        initialization_error: Option<String>,
    },
    /// A direct write to one of Reflection's internal public metadata mirrors.
    ReflectionReadOnlyProperty {
        /// Property name without the leading `$`.
        property: String,
    },
    /// A property argument whose declared storage cannot satisfy a typed by-reference
    /// parameter. PHP raises the call-site `TypeError` before the callee body runs; lowering
    /// reports this exact message and skips the callee.
    ReferenceArgumentType {
        /// The complete diagnostic prefix through `must be of type T, `; lowering appends
        /// the property's CURRENT runtime type and ` given`.
        prefix: String,
        /// The declared parameter type the property's current value must satisfy.
        expected: PhpType,
        /// Whether a current value could satisfy the parameter. A union/mixed property needs
        /// the runtime guard; a concrete disjoint type throws unconditionally.
        conditional: bool,
        /// Whether the place is an UNTYPED property. PHP weakly coerces its current value to
        /// a declared scalar by-reference parameter; a declared property (including `mixed`)
        /// is checked without coercion.
        coerces_weakly: bool,
        /// The declared property type's PHP name, used by the unconditional path.
        given: String,
    },
}

/// Checker-selected native property storage and any indirect-write refusal at one call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayPushPropertyPlan {
    /// The proven receiver class, or `None` when specialization requires dynamic property access.
    pub class_name: Option<String>,
    /// PHP's catchable Error at reference binding, before evaluating later arguments.
    pub rejection: Option<String>,
    /// Whether lowering may bind a managed live reference to this exact property slot.
    pub live_addressable: bool,
}

/// Checker-selected treatment of one plain-local `$target =& $source` site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefAliasGroupDecision {
    /// Form the explicit alias group and publish stores without changing straight-line storage.
    Publish,
    /// Form the group and box eligible frame-owned members of this rebinding generation because
    /// a conditional ordinary write needs one layout on every path. Each generation is decided
    /// independently; an external member makes only its own generation Legacy.
    PublishConditional,
    /// Keep the legacy reference lowering without forming a publication group.
    Legacy,
    /// Legacy because the site sits inside a conditional (its scan depth is above zero), so the
    /// binding may not execute on every path. Behaves exactly like `Legacy` everywhere; the
    /// distinct value lets lowering skip whole-frame payload-metadata retypes that would be
    /// unsound when the cell identity is path-dependent.
    LegacyConditional,
}

/// Alias-publication state for plain-local reference-alias sites: the per-site publication
/// decisions, plus the conditional-site inventory lowering consults to skip whole-frame
/// payload-metadata retypes whose aliased cell identity would be path-dependent.
#[derive(Debug, Default)]
pub struct RefAliasGroupDecisions {
    /// Publication mode per site, keyed by `(body scope, statement span, target name, source name)`.
    pub decisions: HashMap<(String, Span, String, String), RefAliasGroupDecision>,
    /// Every reference-assignment site sitting at a syntactic conditional depth above zero,
    /// keyed by `(body scope, statement span, target name)` — deliberately WITHOUT the source
    /// name: a non-variable source (array element, property, call) is staged through a synthetic
    /// local at lowering time, so no per-site publication decision is recorded for it and its
    /// source name is not reproducible there. Lowering consults this set to skip the whole-frame
    /// payload-metadata retype inside a conditional arm for EVERY source shape. The consult is a
    /// pure predicate — skipping a metadata retype is idempotent, unlike a kill or retype decision
    /// that releases and re-binds — so an optimizer clone carrying the same span answers the same
    /// skip on both copies, and this set is deliberately NOT chained into
    /// `local_binding_decision_spans()`.
    pub conditional_sites: HashSet<(String, Span, String)>,
    /// Names passed to a REJECTS-NULL by-reference position in each body scope,
    /// keyed by `(body scope, local name)`. The checker refuses to box these names
    /// and routes their whole component Legacy (`component_passed_by_ref`), so
    /// lowering must not force-box them either: a typed by-reference callee that
    /// rejects null would read the box pointer as the payload (measured misread
    /// and segfault where clean main prints the PHP output — review R10 GLM F-1).
    /// Null-admitting and builtin in-place by-ref positions are deliberately NOT
    /// exported: their storage is compiler-managed and boxable, so they stay in
    /// the force-box set and keep publishing, matching the planner (review R16
    /// deepseek P1 — the old broader export desynchronized the two sides).
    pub passed_by_ref_locals: HashSet<(String, String)>,
    /// Static locals of each body scope, keyed by `(body scope, local name)`. A static's
    /// slot outlives the call and keeps its declared representation, so lowering must not
    /// force-box an alias component holding one: the promotion would widen the static's
    /// slot to Mixed while `init_static_local` still stores the raw payload (measured
    /// segfault where PHP and clean main exit 0 — review R12 GLM F-1).
    pub static_locals: HashSet<(String, String)>,
    /// Names bound to a FOREIGN cell through a non-variable reference-assignment source
    /// (property `& $o->v`, static property `& S::$sv`, by-ref call return `& cell()`),
    /// keyed by `(body scope, local name)`. The cell belongs to another owner and keeps
    /// its representation, so lowering must not force-box an alias component holding one:
    /// the boxed store would write a box pointer into the foreign raw cell (measured
    /// segfault exit 139 where PHP and clean main exit 0 — review R13 GLM F-1).
    pub foreign_cell_locals: HashSet<(String, String)>,
    /// By-reference closure captures of each body scope, keyed by `(body scope, local name)`.
    /// A captured cell belongs to the enclosing frame and keeps its representation, so
    /// lowering must not force-box an alias component holding one (measured segfault on
    /// the multi-call conditional-rebind-onto-capture shape where clean main exits 0 —
    /// review R13 deepseek F-1). The lowering's own `caller_owned_ref_locals` only sees
    /// `function().params`, which never lists closure captures.
    pub by_ref_capture_locals: HashSet<(String, String)>,
}

/// Ordinary stores boxed for a conditional alias generation, keyed by
/// `(body scope, statement span, local name)`. This is separate from the span-keyed general
/// mixed-storage map because generic clones preserve template spans but have distinct body scopes.
pub type RefAliasMixedStorageStoreSites = HashSet<(String, Span, String)>;

#[derive(Debug)]
/// Aggregate result of type checking, carrying type environments, declarations,
/// class metadata, warnings, FFI data, and required libraries forward to optimizer,
/// codegen, and linker setup.
pub struct CheckResult {
    /// Default expressions php-src evaluates when execution reaches a class or trait statement
    /// whose properties compatibly redeclare a used trait's, keyed by class or trait name. A
    /// trait has no `ClassInfo`, so lowering reads its entry here.
    pub trait_collision_defaults: HashMap<String, Vec<crate::types::TraitCollisionDefault>>,
    /// How each user class-like is bound (compile time or at its statement) and where its
    /// trait-imported properties come from.
    pub class_binding: crate::types::ClassBindingFacts,
    /// Every instantiation a call site asked for, as (template name, type arguments).
    ///
    /// The pipeline splices one declaration per entry into the program and re-checks, because
    /// lowering walks the AST rather than the checker's tables.
    pub requested_instantiations: Vec<(String, crate::generics::Bindings)>,
    /// Typed clones of user functions that direct calls handing on a promotable `array<int>`
    /// asked for; spliced like the instantiations above (`generics::promotable_clones`).
    pub requested_promotable_clones: Vec<crate::generics::promotable_clones::PromotableCloneRequest>,
    /// `(enclosing body scope, call span)` -> the instantiated function that call resolved to.
    ///
    /// Consumed by lowering with the same scope spelling. The scope is required because generic
    /// clones preserve their template span; this differs from the optimizer's span-only clone
    /// veto set. See `Checker::generic_call_sites` for why lowering cannot re-derive it.
    pub generic_call_sites: HashMap<(String, Span), String>,
    /// Every generic CLASS instantiation a `new` asked for, as (template key, type arguments).
    pub requested_class_instantiations: Vec<(String, crate::generics::Bindings)>,
    /// The generic METHOD instantiations this round asked for.
    pub requested_method_instantiations: Vec<((String, String), crate::generics::Bindings)>,
    /// (enclosing body scope, call site) -> the instantiated method name that site selected.
    pub generic_method_sites: std::collections::HashMap<
        (String, crate::span::Span),
        std::collections::BTreeSet<String>,
    >,
    /// (enclosing body scope, `new` site) -> the instantiated class it resolved to, consumed by
    /// `generics::classes` as an AST rewrite. See `Checker::generic_new_sites` for the key.
    pub generic_new_sites: HashMap<(String, Span), std::collections::BTreeSet<String>>,
    /// Whether the checked source can call `eval()` anywhere, including code the optimizer may
    /// later remove. EIR lowering keeps an unresolved declared-initializer constant on the
    /// eval-aware runtime lookup instead of reading native global storage when this is set.
    pub program_contains_eval: bool,
    /// Whether the program can build objects of its own classes from data it does not write
    /// itself (`unserialize()` by any spelling, session decoding, PDO or mysqli object fetches,
    /// `eval()`). The checker typed every untyped instance property `Mixed` for it, and lowering
    /// and codegen keep every declared class and the SPL hooks for runtime-named hydration on
    /// the same fact (`Module::can_hydrate_objects`).
    pub program_can_hydrate_objects: bool,
    /// The part of `program_can_hydrate_objects` that does not come from `eval()`: the program
    /// names `unserialize` by some spelling or injects the session decoder. Lowering and codegen
    /// keep every declared class and the SPL hooks on this fact (`Module::can_hydrate_objects`);
    /// a literal `eval()` is tracked by the eval-demand analysis instead.
    pub program_names_unserialize: bool,
    /// Literal names a compiled `define()` declares anywhere in the checked source, including
    /// calls inside functions. These names keep the native global lookup even in an eval-aware
    /// program, because the compiled call writes native storage rather than an eval context.
    pub native_defined_constants: HashSet<String>,
    pub global_env: TypeEnv,
    pub functions: HashMap<String, FunctionSig>,
    pub function_attribute_names: HashMap<String, Vec<String>>,
    pub function_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    pub callable_param_sigs: HashMap<(String, String), FunctionSig>,
    /// Function names written as string literals where a declared `callable` keeps the
    /// string. Runtime string dispatch must reach each of them, including builtins it would
    /// not resolve from an arbitrary runtime name.
    pub declared_callable_names: std::collections::BTreeSet<String>,
    /// Proven return-to-parameter storage aliases for source-declared callables.
    pub(crate) return_alias_summaries: ReturnAliasSummaries,
    #[allow(dead_code)]
    pub callable_return_sigs: HashMap<String, FunctionSig>,
    #[allow(dead_code)]
    pub callable_array_return_sigs: HashMap<String, FunctionSig>,
    pub interfaces: HashMap<String, InterfaceInfo>,
    pub classes: HashMap<String, ClassInfo>,
    pub enums: HashMap<String, EnumInfo>,
    pub packed_classes: HashMap<String, PackedClassInfo>,
    pub extern_functions: HashMap<String, ExternFunctionSig>,
    pub extern_classes: HashMap<String, ExternClassInfo>,
    pub extern_globals: HashMap<String, PhpType>,
    pub required_libraries: Vec<String>,
    /// Subset of `required_libraries` whose bridge runtime some call site may reach.
    ///
    /// A library missing here was required only for extension identity by calls that
    /// lower natively; EIR feature discovery remains authoritative for surviving calls.
    pub runtime_bridge_libraries: Vec<String>,
    /// Libraries required by builtins named as callable values (`name(...)`, a string
    /// callback, or a literal kept by a declared `callable`).
    ///
    /// The reachability usage scan sees only direct calls, so it cannot prove that a callable
    /// reference died with a pruned declaration; reconciliation keeps these libraries, and
    /// their bridge runtimes, linked.
    pub callable_builtin_libraries: Vec<String>,
    pub warnings: Vec<CompileWarning>,
    /// Statically-decided access violations lowered to runtime exception throws,
    /// keyed by the owning body scope and the source span of the offending
    /// call/assignment. The scope half is `current_loop_storage_scope`; a trait body is
    /// checked once per using class, so its spans alone cannot identify which class's
    /// property/method the site resolved against.
    pub throw_access_sites: HashMap<(String, Span), ThrowAccessInfo>,
    /// Authoritative checker result types for builtin calls, keyed by call span.
    pub builtin_call_types: HashMap<Span, PhpType>,
    /// Closure literals whose checked source bodies contain yield, keyed by source identity.
    pub closure_generator_spans: HashSet<Span>,
    /// Contextual PHP parameter types inferred for closure literals passed to array callbacks,
    /// keyed by the closure expression's span. Lowering replays these hints so the compiled
    /// closure parameter matches the element/accumulator type the checker already proved.
    pub closure_param_hints: HashMap<Span, Vec<PhpType>>,
    /// Closures whose body was checked with its variadic collector as an exact `array`, keyed by
    /// the closure expression's span. Lowering gives those bodies a boxed collector local.
    pub keyed_variadic_closures: HashSet<Span>,
    /// Native array_push property decisions, scoped to the body and original place span.
    pub array_push_property_plans: HashMap<(String, Span), ArrayPushPropertyPlan>,
    /// Checked member receiver types by body scope and source node; conflicting visits are None.
    pub member_receiver_types: HashMap<(String, Span), Option<PhpType>>,
    /// Source-point element proofs for declared-array appends; conflicts disable projection.
    pub array_append_element_types: HashMap<(String, Span), Option<PhpType>>,
    /// Checked scalar views of element-forming values; conflicting visits disable projection.
    pub element_value_views: ElementValueViews,
    /// Source-point value read contracts; these never change a local's reference storage.
    pub local_value_read_types: LocalValueReadTypes,
    /// Checker-authorized call-argument sites that may widen one local to a boxed Mixed cell.
    pub boxed_reference_promotion_sites: HashMap<(String, Span), HashSet<String>>,
    /// Reads proven to use native buffers on every checker visit to the source span.
    /// Buffer bounds checks cannot invoke PHP warning handlers.
    pub buffer_read_sites: HashSet<Span>,
    /// See `Checker::scalar_guard_arg_sites`: arguments whose parameter binding, and returned
    /// expressions whose declared scalar return, can throw `TypeError` at run time, kept
    /// observable by the post-typecheck optimizer.
    pub scalar_guard_arg_sites: HashSet<Span>,
    /// Store sites that box a local on ONE path of a branch while the path that skips the store
    /// keeps a concrete value (`Checker::regex_output_rebind_sites`). A subset of the
    /// `mixed_storage_store_sites` keys. The post-typecheck optimizer keeps the code after such
    /// a branch out of its arms: it was checked against `mixed`, which the skipping path does
    /// not hold.
    pub branch_boxed_store_sites: HashSet<Span>,
    /// Property reads whose receiver is a nullable object union (`C|null`) at the source point.
    /// The post-typecheck optimizer keeps a tail containing one out of the arms of an
    /// `if`/`switch`/`try`: the tail was checked against the joined nullable type, while the
    /// path that did not assign the object holds a `Void` receiver that property lowering does
    /// not support. See `Checker::nullable_property_read_sites`.
    pub nullable_property_read_sites: HashSet<Span>,
    /// See `Checker::first_class_builtin_call_types`.
    pub first_class_builtin_call_types: HashMap<Span, PhpType>,
    /// Fixed-point array-local storage contracts keyed by function-like scope and loop span.
    pub loop_storage_types: LoopStorageTypes,
    /// `(function-like scope, local name)` pairs for `string` locals that are a `++`/`--`
    /// target, so EIR lowering can give them boxed `Mixed` storage from their first store.
    pub string_incdec_locals: HashSet<(String, String)>,
    /// `(local name, value span)` of each store into a declared `int`, `float`, `string` or
    /// `bool` local that binds like a parameter of that type, with the declared type; a `++`/`--`
    /// of a declared `int` local is keyed by its own span. EIR lowering converts or checks
    /// exactly these stores (`Checker::record_declared_scalar_store`).
    pub typed_scalar_store_sites: HashMap<(String, Span), PhpType>,
    /// The `unset()` arguments whose local binding the checker killed, as span -> the SET of local
    /// NAMES killed at that position, so EIR lowering abandons the old frame slot (after releasing
    /// its value) instead of null-storing into it.
    ///
    /// The name is half the key because parser-synthesized nodes and generic clones can give
    /// different locals one span within a parsed source. `Span` already packs source identity, so
    /// equal coordinates in distinct physical files are distinct keys. The value is a SET so one
    /// local's decision cannot evict another local's decision at a shared span.
    ///
    /// The name does not make the key unique: duplicated or cloned AST nodes can carry the same
    /// name and span. `checker::binding_decision_ambiguity` counts nodes per role and REJECTS a
    /// key that names more than one, so an ambiguous decision is a compile error rather than a
    /// silent re-bind. Ref-alias decisions additionally include body scope in both their key and
    /// tally so generic monomorphizations remain distinct.
    pub local_bind_kill_sites: HashMap<Span, HashSet<String>>,
    /// Unconditional statement-form unsets allowed to detach an ordinary promoted reference.
    /// Unlike binding kills, these preserve the checker's escaped-reference type restrictions.
    /// Lowering keeps the old capture storage type and retires only this binding's cell owner.
    pub local_ref_detach_sites: HashMap<Span, HashSet<String>>,
    /// The statement-form assignments the checker re-bound to a fresh binding of an incompatible
    /// type, as span -> the SET of local NAMES re-bound at that position, so EIR lowering mints a
    /// new slot there. Read by `crate::ir_lower` alongside `local_bind_kill_sites`, and keyed the
    /// same way for the same reasons — see that field.
    pub local_retype_sites: HashMap<Span, HashSet<String>>,
    /// Every statement-form assignment to a local the checker's syntactic pre-scan marked as
    /// whole-frame boxed `Mixed` storage (a branch-divergently assigned local), as span -> the SET
    /// of local NAMES boxed at that position, so EIR lowering declares the slot boxed before the
    /// FIRST store instead of inferring it from the first stored value.
    ///
    /// Keyed like the other two decision maps and for the same reason — see
    /// `local_bind_kill_sites` — and checked by `checker::binding_decision_ambiguity` against the
    /// same statement-form-assignment tally the retype decisions use, because both roles name
    /// exactly that node kind.
    ///
    /// The value is a SET because parser-synthesized nodes and clones can mark different locals at
    /// one span within a parsed source; one name's insert must not evict another's. `Span` source
    /// identity separates distinct physical files. Same-name nodes sharing a key remain genuinely
    /// ambiguous and are rejected by the ambiguity pass.
    pub mixed_storage_store_sites: HashMap<Span, HashSet<String>>,
    /// Ordinary stores boxed for a conditional reference-alias generation. The body scope is
    /// part of every key so monomorphized bodies that preserve one template span cannot retire
    /// or authorize one another's stores.
    pub ref_alias_mixed_storage_store_sites: RefAliasMixedStorageStoreSites,
    /// Plain-local reference-alias sites whose publication mode was decided by the syntactic
    /// pre-scan, plus the conditional-site inventory lowering consults to skip whole-frame
    /// payload-metadata retypes for sources that record no publication decision. Absent sites,
    /// including eval fragments with empty maps, keep the legacy reference lowering. The body
    /// scope, target and source names are part of the key so one position or a same-named local
    /// in another body cannot authorize a different alias pair.
    pub ref_alias_group_decisions: RefAliasGroupDecisions,
    /// Local array writes promoted to hash storage because their integer key may skip a slot of
    /// a non-empty packed array, as span -> the SET of local NAMES written there. Keyed like
    /// `local_bind_kill_sites`; the decision is idempotent, so post-typecheck clones need no veto.
    pub sparse_key_write_sites: HashMap<Span, HashSet<String>>,
    /// Key-preserving sort calls (`asort`, `ksort` with a string flag, ...) whose packed receiver
    /// the checker retyped as an int-keyed hash, as call span -> the locals sharing that cell.
    /// Lowering promotes the list to a hash at exactly these calls and nowhere else.
    pub array_layout_change_sites: HashMap<Span, HashSet<String>>,
    /// Typed scalar packed locals that may be promoted to a hash at run time; see
    /// [`PromotableArrays`].
    pub promotable_arrays: PromotableArrays,
}

impl CheckResult {
    /// Every span carrying a local-binding decision: kills, reference detaches, retypes, stores
    /// and explicit reference-alias publication decisions.
    ///
    /// Handed to the post-typecheck optimizer as a conservative span-only veto set. General
    /// binding maps are consulted by span/name; alias decisions and derived stores additionally
    /// include body scope at their lowering consult. Any pass that CLONES an AST node carrying one
    /// of these spans could hand one decision to two syntactic sites — and abandoning a binding is
    /// not idempotent. The invariant is therefore on the OPTIMIZER as a whole: no pass may clone a
    /// node carrying one of these spans, and a pass
    /// that clones must consult this set and veto itself. Two passes clone today and both are
    /// guarded through `optimize::control::binding_decisions` — DCE's tail-sinking
    /// (`optimize::control::dce`) and the single-case switch rewrite reached from the prune and
    /// normalize phases (`optimize::control::switch::prune_switch_stmt`), which materializes a
    /// `switch` default body into both branches of a synthesized `if`.
    ///
    /// The mixed-storage store sites are included even though their consumer — declaring the slot
    /// `Mixed` when the local has none yet, and storing at `Mixed` rather than at the value's own
    /// type — IS idempotent under duplication (the second clone finds the slot already declared,
    /// and substitutes the same type). They are kept singular anyway because
    /// the ambiguity check that runs in the checker counts the nodes of the ORIGINAL program: a
    /// pass that cloned one of these statements afterwards would create a second site for a key
    /// that check already cleared, and "the decision names exactly one node" is the invariant the
    /// two halves of this feature are built on. The cost is one lost tail-sink per boxed local,
    /// plus one un-rewritten single-case switch per boxed local assigned in a `default` body.
    pub fn local_binding_decision_spans(&self) -> HashSet<Span> {
        self.local_bind_kill_sites
            .keys()
            .chain(self.local_ref_detach_sites.keys())
            .chain(self.local_retype_sites.keys())
            .chain(self.mixed_storage_store_sites.keys())
            .chain(
                self.ref_alias_mixed_storage_store_sites
                    .iter()
                    .map(|(_, span, _)| span),
            )
            .chain(self.ref_alias_group_decisions.decisions.keys().map(|(_, span, _, _)| span))
            .chain(
                self.boxed_reference_promotion_sites
                    .keys()
                    .map(|(_, span)| span),
            )
            .copied()
            .collect()
    }

    /// Every local NAME the mixed-storage marking compiled as boxed `mixed` frame storage.
    ///
    /// Handed to the post-typecheck constant propagator, which must not replace a read of one of
    /// these with a literal: the local is bound `mixed` for its whole frame and EIR lowering
    /// stores and reads it through that one type, so a literal of a concrete type hands lowering a
    /// view the checker never approved. See `optimize::binding_decisions`.
    ///
    /// Names in a supported conditional alias component are included from their PublishConditional
    /// decisions too, since a target boxed at its alias site need not have an ordinary assignment span.
    /// This is the NAMES, not the spans, because the consumer is name-keyed. It is also a
    /// program-wide union rather than per-body: the AST passes have no body identity to key on,
    /// and over-approximating only costs constant propagation on a name some other body boxed.
    pub fn mixed_storage_local_names(&self) -> HashSet<String> {
        let mut names: HashSet<String> = self.mixed_storage_store_sites
            .values()
            .flatten()
            .cloned()
            .chain(
                self.ref_alias_mixed_storage_store_sites
                    .iter()
                    .map(|(_, _, name)| name.clone()),
            )
            .collect();
        // A conditional alias target can be boxed before its first ordinary assignment (or have
        // no ordinary assignment at all), so its name need not occur in the store-site values.
        // Only PublishConditional generations box eligible members from their ordinary stores;
        // straight-line Publish decisions and Legacy/absent sites must not widen constant
        // propagation. The general and scoped derived-store sets above cover those writes.
        for ((_, _, target, source), decision) in &self.ref_alias_group_decisions.decisions {
            if *decision == RefAliasGroupDecision::PublishConditional {
                names.insert(target.clone());
                names.insert(source.clone());
            }
        }
        names
    }
}

/// Runs type checking using the host platform (auto-detected from the build environment).
/// Returns `Ok(CheckResult)` on success, or `Err(CompileError)` if type checking fails.
/// The `CheckResult` carries the resolved type environment, function signatures, class
/// metadata, warnings, and any required native libraries for linking.
/// Delegates to `check_with_options` with default `CheckOptions`.
#[allow(dead_code)]
pub fn check(program: &Program) -> Result<CheckResult, CompileError> {
    check_with_options(program, checker::CheckOptions::default())
}

/// Runs type checking using the host platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). Returns `Ok(CheckResult)` on success, or
/// `Err(CompileError)` if type checking fails.
#[allow(dead_code)]
pub fn check_with_options(
    program: &Program,
    options: checker::CheckOptions,
) -> Result<CheckResult, CompileError> {
    check_with_options_and_bounds(program, options, &crate::generics::GenericContext::default())
}

/// Runs type checking on the host platform, answering the bound obligations that generic class
/// instantiation left behind.
///
/// The host-target counterpart of [`check_with_target_and_bounds`]; see it for why the
/// obligations travel separately from the program.
pub fn check_with_options_and_bounds(
    program: &Program,
    options: checker::CheckOptions,
    generics: &crate::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    checker::check_types_with_options(program, Target::detect_host(), options, generics)
}

/// Runs type checking targeting a specific platform (e.g., Linux instead of the host macOS).
/// Returns `Ok(CheckResult)` on success, or `Err(CompileError)` if type checking fails.
/// The target affects FFI metadata, required library resolution, and platform-specific type behavior.
/// Delegates to `check_with_target_and_options` with default `CheckOptions`.
///
/// No longer called by the compile pipeline directly (it now threads `CheckOptions`
/// via `check_with_target_and_options`), so this is dead code outside of tests.
#[allow(dead_code)]
pub fn check_with_target(program: &Program, target: Target) -> Result<CheckResult, CompileError> {
    check_with_target_and_options(
        program,
        target,
        checker::CheckOptions::default(),
        &crate::generics::GenericContext::default(),
    )
}

/// Runs type checking targeting a specific platform, answering the bound obligations that
/// generic class instantiation left behind.
///
/// The entry point for a caller driving [`crate::generics::monomorphize`] by hand: instantiating
/// `Box<User>` is syntax, but deciding that `User` satisfies `T : Entity` needs this checker's
/// class table, so the obligations travel from the one pass to the other.
#[allow(dead_code)]
pub fn check_with_target_and_bounds(
    program: &Program,
    target: Target,
    generics: &crate::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    check_with_target_and_options(
        program,
        target,
        checker::CheckOptions::default(),
        generics,
    )
}

/// Runs type checking targeting a specific platform with explicit `CheckOptions`
/// (e.g. `--strict-locals`). Returns `Ok(CheckResult)` on success, or
/// `Err(CompileError)` if type checking fails.
pub fn check_with_target_and_options(
    program: &Program,
    target: Target,
    options: checker::CheckOptions,
    generics: &crate::generics::GenericContext,
) -> Result<CheckResult, CompileError> {
    checker::check_types_with_options(program, target, options, generics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Platform;
    use crate::codegen::platform::{Arch, Target};

    /// Parses PHP source text into an AST for use in tests.
    fn parse_program(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        crate::parser::parse(&tokens).expect("parse failed")
    }

    /// Verifies that hashing builtins (here `md5`) require the pure-Rust
    /// `elephc_crypto` bridge on EVERY target after the Phase 2 migration off
    /// CommonCrypto/libcrypto — not the old linux-only system `crypto` library
    /// (which previously left macOS with no required library).
    #[test]
    fn test_hash_builtin_requires_elephc_crypto_on_all_targets() {
        let program = parse_program("<?php echo md5(\"abc\");");

        let linux = check_with_target(&program, Target::new(Platform::Linux, Arch::AArch64))
            .expect("linux type check failed");
        assert_eq!(linux.required_libraries, vec!["elephc_crypto"]);

        let mac = check_with_target(&program, Target::new(Platform::MacOS, Arch::AArch64))
            .expect("mac type check failed");
        assert_eq!(mac.required_libraries, vec!["elephc_crypto"]);
    }

    /// Verifies enum class metadata preserves flattened trait relation data for runtime reflection.
    #[test]
    fn test_enum_class_info_preserves_trait_metadata() {
        let program = parse_program(
            r#"<?php
trait EnumMetaTrait {
    public function original() {}
}
enum EnumMetaTarget {
    use EnumMetaTrait {
        original as aliasOriginal;
    }
    case Ready;
}
"#,
        );

        let result = check(&program).expect("type check failed");
        let enum_class = result
            .classes
            .get("EnumMetaTarget")
            .expect("missing enum class metadata");

        assert_eq!(enum_class.used_traits, vec!["EnumMetaTrait"]);
        assert_eq!(
            enum_class.trait_aliases,
            vec![(
                "aliasOriginal".to_string(),
                "EnumMetaTrait::original".to_string()
            )]
        );
    }
}

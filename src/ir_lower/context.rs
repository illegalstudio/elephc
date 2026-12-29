//! Purpose:
//! Holds per-function AST-to-EIR lowering state: builder cursor, local slots,
//! local type facts, data interning, and active loop targets.
//!
//! Called from:
//! - `crate::ir_lower::function`, `crate::ir_lower::stmt`, and `crate::ir_lower::expr`.
//!
//! Key details:
//! - PHP locals remain addressable slots in this initial lowering pass. SSA
//!   values represent loads, stores, and operation results around those slots.
//! - Control-flow joins can reload locals from slots, so Phase 03 does not need
//!   to synthesize block-parameter phis for every PHP variable yet.

mod string_append;
mod reflection_locals;
mod escaped_callables;
pub(crate) use reflection_locals::ReflectionBindings;

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ir::{
    BlockId, Builder, DataId, DataPool, Effects, Function, Immediate, IrType, LocalKind,
    LocalSlotId, Op, Ownership, ValueId,
};
use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, Stmt, TypeExpr};
use crate::span::Span;
use crate::types::{
    array_storage_conversion, join_array_storage_conversion, ClassInfo, EnumInfo,
    ExternClassInfo, ExternFunctionSig, FunctionSig, InterfaceInfo, PackedClassInfo, PhpType,
    ReturnAliasSummaries, ReturnArgAlias, ThrowAccessInfo, TypeEnv,
};

/// Value returned by expression lowering with its PHP metadata.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LoweredValue {
    pub value: ValueId,
    pub ir_type: IrType,
}

/// A renumbering builtin's receiver that lowering ran on a packed copy, where the checker kept
/// the int-keyed hash.
///
/// `usort`, `array_unshift`, and `array_splice` only run on packed lists. The local becomes the
/// rebuilt hash only after the call returns, so a throwing comparator leaves it the hash the
/// checker typed it as.
#[derive(Clone, Debug)]
pub(crate) struct PendingReceiverLayout {
    /// The PHP local the builtin receives by reference.
    pub(crate) local: String,
    /// The hidden temporary the builtin ran on, or `None` when it ran on the local itself.
    pub(crate) staged: Option<String>,
    /// The int-keyed hash type the checker kept for the local.
    pub(crate) layout: PhpType,
}

/// One reachable edge into a control-flow join, deferred so the join can convert it later.
///
/// `if` chains, lazily evaluated expressions and `switch` statements record one per edge and
/// reconcile them in `stmt::conditionals::finish_if_type_join`.
#[derive(Clone)]
pub(crate) struct IfArmExit {
    /// Empty block filled after every sibling edge has been lowered.
    pub tail: BlockId,
    /// Flow-sensitive local types at the end of this edge.
    pub types: TypeEnv,
    /// Definitely-initialized slots at the end of this edge.
    pub initialized: HashSet<LocalSlotId>,
    /// Compile-time callable targets that remain valid at the end of this edge.
    pub static_callables: HashMap<String, StaticCallableBinding>,
    /// Reflection targets that remain valid at the end of this edge.
    pub reflection: ReflectionBindings,
}

/// Loop-control target pair for `break` and `continue`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopFrame {
    pub break_block: BlockId,
    pub continue_block: BlockId,
    pub cleanup: Option<LoopCleanup>,
    /// Published owner for a foreach source that can run user code while the
    /// iterator is initialized. It protects temporary sources through catches.
    pub source_owner: Option<(LocalSlotId, Span)>,
    /// Lifetime reference a by-reference `foreach` took on a borrowed element or property source,
    /// so the loop keeps iterating live storage even if the body drops the parent that owned it
    /// (issues #580 and #642). Released on every exit that skips the loop's own exit block,
    /// exactly like `cleanup`.
    pub source_pin: Option<LoopCleanup>,
    /// Mixed slot owning a `getIterator()` result produced inside `Op::IterStart`.
    ///
    /// Published before `IterStart` and retired with `PopCallOperandOwner` then
    /// `ReleaseLocalSlot` on every exit that skips the loop's own exit block.
    /// Innermost `break` and `continue` must not retire it here: they keep using
    /// the iterator, and the exit block owns the normal-completion retire.
    pub iterator_owner: Option<(LocalSlotId, Span)>,
    /// Addressable iterator state whose owned relocation anchors need `IterEnd` cleanup.
    pub iterator_cleanup: Option<(LocalSlotId, Span)>,
    /// Reference a by-reference `foreach` holds on the OBJECT whose property slot owns the
    /// borrowed container, when that object is a temporary the loop reached through -- an array
    /// element, a call result (issue #690). Released on every exit, exactly like `source_pin`.
    pub receiver_pin: Option<LoopCleanup>,
}

/// Cleanup that must run when control leaves a loop without visiting its exit block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopCleanup {
    pub value: LoweredValue,
    pub span: Span,
}

/// Active `finally` body that must run before selected control-flow exits.
#[derive(Debug, Clone)]
pub(crate) struct FinallyFrame {
    pub body: Vec<Stmt>,
    pub run_on_throw: bool,
    pub handler_cleanup: Option<(i64, Span)>,
    /// Loop-stack length when the frame was pushed, so the loops enclosing the protected region
    /// have indices `0..loop_depth` and the ones opened inside it start at `loop_depth`. A
    /// `break`/`continue` whose target loop INDEX is strictly below `loop_depth` leaves the
    /// region and must run the frame; one whose target index is `loop_depth` or more stays
    /// inside and must not (`run_innermost_finally` skips when `loop_depth <= target`).
    pub loop_depth: usize,
}

/// Compile-time callable target tracked for straight-line local FCC calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StaticCallableBinding {
    UserFunction(String),
    ExternFunction(String),
    Builtin(String),
    Closure {
        name: String,
        signature: FunctionSig,
        captures: Vec<ClosureCapture>,
        return_alias: ReturnArgAlias,
        /// Requires scalar/nonthrowing call gates for newly preserved loop facts.
        loop_guarded: bool,
        /// Allows direct calls only at spans admitted by the numeric loop proof.
        numeric_loop_guarded: bool,
    },
    StaticMethod {
        receiver: StaticReceiver,
        method: String,
    },
    StaticMethodDescriptor {
        receiver: StaticReceiver,
        method: String,
    },
    InstanceMethod {
        object: Box<Expr>,
        /// Static class of `object` when the callable was created; the local may change later.
        class_name: String,
        method: String,
        signature: FunctionSig,
        direct_call: bool,
    },
}

/// Captured closure value recorded at closure creation time for static calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClosureCapture {
    pub value: ValueId,
    /// Caller local whose reference cell this capture exposes to the closure body.
    pub by_ref_local: Option<String>,
}

/// Records one temporary owner published while a call argument list is evaluated.
#[derive(Debug, Clone)]
pub(crate) struct CallArgumentEvaluationOwner {
    pub value: Option<ValueId>,
    pub borrow: Option<ValueId>,
    pub temp_name: String,
    pub slot: LocalSlotId,
    pub span: Span,
    /// Payload type when this slot owns a managed reference cell instead of a value.
    pub ref_cell_payload: Option<PhpType>,
    /// Whether this is an intermediate receiver alias created for one nested ref argument.
    pub scoped_receiver_alias: bool,
    /// Whether the pinned source was a borrow the expression did not own (a loaded parameter
    /// or local): a user call then keeps borrowing it and the pin retires after the call.
    pub pins_borrowed_source: bool,
}

/// Class-like parameter checks one call defers until all of its arguments were evaluated.
///
/// PHP evaluates every argument before it checks any declared parameter type, so a `mixed`
/// argument bound to `?T` must not throw before a later argument's side effects run. The
/// decision is taken from the source's type when it is evaluated; the check itself runs in
/// parameter order once the call's operands are complete.
#[derive(Debug, Clone)]
pub(crate) struct DeferredObjectParamChecks {
    /// Expression depth of the call whose arguments record into this frame.
    pub expression_depth: usize,
    /// Regular parameters that need the runtime class check, in recording order.
    pub checks: Vec<DeferredObjectParamCheck>,
    /// Whether an earlier parameter's scalar check was deferred to the same ordered pass
    /// (`scalar_param_guards`): a later class check then waits too, so the first invalid
    /// parameter in declaration order is the one reported.
    pub scalar_deferred: bool,
}

/// One class-like parameter check a call runs once all of its arguments were evaluated.
#[derive(Debug, Clone)]
pub(crate) struct DeferredObjectParamCheck {
    /// Regular parameter index.
    pub index: usize,
    /// Source span of the argument, for the `called in ... on line N` suffix.
    pub span: Span,
    /// For a by-reference parameter, the caller local whose CURRENT value is checked: PHP
    /// binds the reference first and reads it at the boundary, after later arguments ran.
    pub reference_local: Option<String>,
    /// A non-reference declared `callable` parameter, whose binding check otherwise runs on
    /// callee entry: the caller runs it here when another parameter of the same call is
    /// checked at the call site, so the first invalid parameter is the one reported.
    pub callable: bool,
}

/// Keeps one call's evaluation owners distinct from nested expression lowering.
#[derive(Debug, Clone)]
pub(crate) struct CallArgumentEvaluationScope {
    pub expression_depth: usize,
    pub owners: Vec<CallArgumentEvaluationOwner>,
    /// Original reference-place loads whose incidental owned value is already protected.
    pub rooted_reference_value_views: HashSet<ValueId>,
    /// Direct native source functions can adopt the call's live property argument owners.
    pub live_property_reference_arguments: bool,
    /// Property by-reference parameter checks read at their source position but raised only
    /// after every argument has evaluated, matching PHP's entry-boundary `TypeError`.
    pub pending_property_type_guards: Vec<PendingPropertyTypeGuard>,
}

/// One property by-reference argument check deferred until the complete argument list ran.
///
/// PHP evaluates every argument before entering the callee, so `f($box->text, later())`
/// still runs `later()` before the incompatible property reference raises. A later argument
/// can also rewrite the very property being passed (`f($box->text, $box->text = 5)`), and PHP
/// checks the value that is current at the call boundary, not the one read at the argument's
/// source position. Lowering therefore records the stabilized place and re-reads it when the
/// call's post-evaluation pass runs; the accepted branch then retires the snapshot.
#[derive(Debug, Clone)]
pub(crate) struct PendingPropertyTypeGuard {
    /// Stabilized property place re-read at the call boundary for the conditional check.
    pub place: Option<Expr>,
    /// Complete diagnostic prefix through `must be of type T, `.
    pub prefix: String,
    /// Declared parameter type used for the dynamic `given` spelling.
    pub expected: PhpType,
    /// Whether the place is an UNTYPED property, whose current value PHP coerces weakly.
    pub coerces_weakly: bool,
    /// Boxed property-value snapshot inspected by the conditional check.
    pub temp: Option<String>,
    /// The callee's copy-in temporary, refreshed to the same call-boundary value.
    pub callee_temp: Option<String>,
    /// Storage representation of `callee_temp`.
    pub callee_temp_ty: Option<PhpType>,
    /// Source span for the throw.
    pub span: Span,
    /// Static diagnostic for the unconditional refusal.
    pub unconditional_message: Option<String>,
    /// Declared parameter this argument binds: a runtime scalar check on a later parameter
    /// must not raise before this one (PHP checks parameters in order).
    pub param_index: usize,
}

/// Staging for one `$target = &call()`, recorded while its source expression is lowered.
///
/// The hidden local and its ref-cell owner slot are declared, and that owner is published in
/// the unwind chain, BEFORE the source expression runs. A selected by-reference lowering then
/// adopts the transferred cell straight into this staging, so the lease is covered by a live
/// cleanup record from before the arguments were evaluated until the alias is bound.
#[derive(Debug, Clone)]
pub(crate) struct ReferenceCallContext {
    /// Expression depth of the call that may transfer a cell, one level inside the assignment.
    pub(crate) depth: usize,
    /// Hidden local that adopts the transferred cell.
    pub(crate) staged: String,
    /// Whether a selected lowering actually adopted a cell into `staged`.
    pub(crate) adopted: bool,
}

/// One by-reference property argument awaiting its post-call write-back and type check.
///
/// PHP keeps a typed property's declaration when it becomes a reference: a callee that writes
/// an incompatible value through `&$obj->prop` raises `TypeError` and leaves the property
/// unchanged. elephc hands the callee a boxed `Mixed` temporary instead (the property's own
/// slot has a different representation), so the caller records the temporary, the stabilized
/// property target, and its declared type here and validates plus writes back after the call.
pub(crate) struct ReferencePropertyGuard {
    /// Synthetic `Mixed` local handed to the callee in place of the property.
    pub temp: String,
    /// Stabilized property target the callee's value is written back to.
    pub place: Expr,
    /// Declaring class name, as PHP prints it in the diagnostic.
    pub class_name: String,
    /// Property name, as PHP prints it in the diagnostic.
    pub property: String,
    /// Declared property type, or `None` for an untyped slot.
    pub declared: Option<PhpType>,
}

/// A local bound to a pointer by-reference parameter, with the parameter's declared type.
struct PointerReferenceBinding {
    slot: LocalSlotId,
    name: String,
    span: Span,
    param_ty: PhpType,
}

/// Rollback point for a speculative statement lowering.
#[derive(Clone)]
pub(crate) struct LoweringSnapshot {
    function: Function,
    insertion_block: Option<BlockId>,
    data: DataPoolLengths,
    local_slots: HashMap<String, LocalSlotId>,
    local_kinds: HashMap<String, LocalKind>,
    local_types: TypeEnv,
    initialized_slots: HashSet<LocalSlotId>,
    /// PHP slots assigned by an already lowered store, including conditional stores.
    assigned_php_local_slots: HashSet<LocalSlotId>,
    constants: HashMap<String, (ExprKind, PhpType)>,
    loop_stack: Vec<LoopFrame>,
    join_edge_arms: Vec<(BlockId, Vec<IfArmExit>)>,
    loop_carried_missing_strings: Vec<HashSet<String>>,
    finally_stack: Vec<FinallyFrame>,
    try_loop_depths: Vec<usize>,
    static_callable_locals: HashMap<String, StaticCallableBinding>,
    static_callable_local_epochs: HashMap<String, u64>,
    reflection_class_locals: HashMap<String, String>,
    reflection_function_locals: HashMap<String, String>,
    reflection_property_locals: HashMap<String, (String, String)>,
    reflection_method_locals: HashMap<String, (String, String)>,
    reflection_arg_array_locals: HashMap<String, Vec<Expr>>,
    fiber_start_sigs: HashMap<String, FunctionSig>,
    ref_bound_locals: HashSet<String>,
    /// Locals widened to a `?int &$v` parameter's inline tagged cell (see `LoweringContext`).
    tagged_ref_locals: HashSet<String>,
    /// Alias-group root for every reference-bound local (`$r = &$c` shares one cell).
    ref_alias_groups: HashMap<String, String>,
    reference_marker_array_locals: HashSet<String>,
    borrowed_element_ref_locals: HashSet<String>,
    ref_cell_owner_locals: HashMap<String, LocalSlotId>,
    ref_cell_bindings: HashMap<String, PhpType>,
    ref_cell_governing: HashMap<String, LocalSlotId>,
    foreach_int_key_locals: HashSet<String>,
    array_conversions: HashMap<String, PhpType>,
    speculating: bool,
    closure_count: usize,
    expression_depth: usize,
    reference_call_context: Option<ReferenceCallContext>,
    refusals: usize,
    scoped_write_scopes: Vec<super::scoped_writes::ScopedWriteScope>,
    taken_owned_temp_values: HashSet<ValueId>,
    call_argument_evaluation_scopes: Vec<CallArgumentEvaluationScope>,
    deferred_object_param_checks: Vec<DeferredObjectParamChecks>,
    borrowed_string_call_operands: HashSet<ValueId>,
    live_native_mutation_locals: HashMap<String, PhpType>,
    /// Provisional offset receiver reads belonging to this speculative function state.
    string_offset_receivers: Vec<(Span, ValueId)>,
    borrowed_string_calls_enabled: bool,
    /// Replay set of locals whose string cast must copy. See `owned_string_cast_locals`.
    owned_string_cast_locals: HashSet<String>,
    /// Casts that borrowed a concrete string local inside this speculative state.
    provisional_borrowed_string_casts: HashSet<String>,
    append_update_cell_aliases: HashSet<String>,
    property_ref_alias_sources: HashMap<String, Expr>,
    pending_static_callable_result: Option<StaticCallableBinding>,
    closure_counter: usize,
    hidden_temp_counter: usize,
    /// Maps captured call values to their active exception-cleanup tokens.
    argument_guards: HashMap<ValueId, ValueId>,
    /// Pending call scopes order capture cleanup by PHP parameter position.
    argument_guard_scopes: Vec<Vec<(usize, ValueId)>>,
    eval_barrier_active: bool,
    /// Variable reads on active null-probe spines; indices, names and call arguments stay normal.
    quiet_undefined_reads: Vec<Option<(String, Span)>>,
    eval_executed: bool,
    consuming_string_append_enabled: bool,
    eval_scope_read_param: Option<String>,
    eval_scope_read_names: HashSet<String>,
    eval_scope_write_names: HashSet<String>,
    eval_scope_flush_names: BTreeSet<String>,
    numeric_closure_sites: std::collections::HashSet<Span>,
    numeric_tracked_locals: std::collections::HashSet<String>,
    final_mixed_locals: std::collections::HashMap<String, std::collections::HashSet<usize>>,
    integer_local_declarations: HashSet<String>,
    conditional_local_declarations: HashSet<String>,
    numeric_proof_sealed: bool,
    pointer_reference_bindings: usize,
    typed_reference_bindings: usize,
}

/// Lengths of append-only intern pools captured for speculative rollback.
#[derive(Clone)]
struct DataPoolLengths {
    strings: usize,
    float_literals: usize,
    global_names: usize,
    function_names: usize,
    class_names: usize,
    method_names: usize,
    property_names: usize,
}

impl DataPoolLengths {
    /// Captures the current length of every intern pool.
    fn capture(data: &DataPool) -> Self {
        Self {
            strings: data.strings.len(),
            float_literals: data.float_literals.len(),
            global_names: data.global_names.len(),
            function_names: data.function_names.len(),
            class_names: data.class_names.len(),
            method_names: data.method_names.len(),
            property_names: data.property_names.len(),
        }
    }

    /// Removes entries interned after the snapshot.
    fn truncate(&self, data: &mut DataPool) {
        data.strings.truncate(self.strings);
        data.float_literals.truncate(self.float_literals);
        data.global_names.truncate(self.global_names);
        data.function_names.truncate(self.function_names);
        data.class_names.truncate(self.class_names);
        data.method_names.truncate(self.method_names);
        data.property_names.truncate(self.property_names);
    }
}

const EVAL_CONTEXT_LOCAL_NAME: &str = "__eir_eval_context";
const EVAL_SCOPE_LOCAL_NAME: &str = "__eir_eval_scope";
const EVAL_GLOBAL_SCOPE_LOCAL_NAME: &str = "__eir_eval_global_scope";
const EVAL_ARGC_LOCAL_NAME: &str = "argc";
const EVAL_ARGV_LOCAL_NAME: &str = "argv";

/// Mutable state for one function body while it is lowered.
pub(crate) struct LoweringContext<'m, 'f> {
    pub builder: Builder<'f>,
    pub data: &'m mut DataPool,
    pub local_slots: HashMap<String, LocalSlotId>,
    pub local_kinds: HashMap<String, LocalKind>,
    pub local_types: TypeEnv,
    /// Nested expression depth separates a reference-assignment call from its argument calls.
    pub(crate) expression_depth: usize,
    /// Printed callable description (`Class::method`) for argument `TypeError` messages.
    pub(crate) call_description: Option<String>,
    /// How the method named by `call_description` is selected, so a scalar-parameter check
    /// can follow the override PHP runs. `None` means unknown: such a check is skipped when
    /// an override binds the parameter differently.
    pub(crate) call_guard_dispatch: Option<crate::ir_lower::expr::GuardDispatch>,
    /// Call span of the `ReflectionMethod::invoke*()` currently dispatching its target.
    ///
    /// Reflection calls run under weak typing in php-src, so an explicitly reflected
    /// `__construct` must publish weak typing — but only that final call. The span keeps
    /// ordinary constructor calls nested in the forwarded arguments on the calling file's
    /// own `strict_types` mode.
    pub(crate) reflected_invoke_call_span: Option<Span>,
    /// The calling file's `strict_types` mode while a `forward_static_call*()` call is lowered
    /// in the coercive mode its callback is bound in. `lower_expr` takes it for the next
    /// expression it lowers (the callback, then each argument), so those are evaluated in the
    /// caller's own mode, and puts it back once that expression is lowered.
    pub(crate) caller_argument_strict_types: Option<bool>,
    /// Source span of the call whose arguments are being lowered, beside `call_description`.
    /// A runtime parameter `TypeError` reports this call's line, as PHP's "called in".
    pub(crate) call_site_span: Option<Span>,
    /// The generated local whose `(int)` cast binds an `int` parameter, with its deprecation.
    pub(crate) implicit_int_local: Option<String>,
    /// A by-reference array receiver whose builtin runs on a copy in another layout, published
    /// back into the local once the call returns. See `PendingReceiverLayout`.
    pub(crate) pending_receiver_layout: Option<PendingReceiverLayout>,
    /// `(expression depth, unrecorded)` while positional arguments of a guarded call are
    /// lowered: scalar-parameter checks wait for parameter-order normalization.
    pub(crate) scalar_guard_deferral: Option<(usize, bool)>,
    /// Set just before the arguments of a call through a statically resolved callable value
    /// (`$f = 'f'; $f($v)`) are lowered: the checker records no argument sites for such a
    /// call, so its scalar-parameter checks decide from the value types. Consumed by the next
    /// argument lowering, so nested calls inside the arguments keep their own records.
    pub(crate) scalar_guards_unrecorded: bool,
    /// The span of the synthetic argument a pipe passes to a first-class callable target
    /// (`$v |> f(...)`): the checker records no site for it, so its scalar check always runs.
    pub(crate) pipe_guard_arg_span: Option<Span>,
    /// Staging published by the enclosing reference assignment, if one is being lowered.
    ///
    /// `finish_reference_return_call` adopts the transferred lease into that staging immediately
    /// after the call, before any caller-side argument or receiver cleanup can throw, and marks
    /// it adopted. The enclosing reference assignment then transfers out of it. Staging that was
    /// never adopted means no selected lowering produced a transferable cell, which is a refused
    /// reference assignment.
    pub(crate) reference_call_context: Option<ReferenceCallContext>,
    /// Live owners for captures introduced by the scoped statement write planners.
    pub(super) scoped_write_scopes: Vec<super::scoped_writes::ScopedWriteScope>,
    /// Values that own a reference transferred out of an already-cleared merge temporary.
    taken_owned_temp_values: HashSet<ValueId>,
    /// Nested owner ledgers for source-order call argument evaluation.
    pub(crate) call_argument_evaluation_scopes: Vec<CallArgumentEvaluationScope>,
    /// By-reference property writes awaiting their post-call declared-type check.
    ///
    /// Call sites snapshot the length before lowering their arguments and drain the entries
    /// added afterwards once the call returns. Entries produced by surfaces that never drain
    /// (a builtin, whose by-reference place lowering already owns the write) stay in the list
    /// unread, which can only skip a check, never reject a compatible value.
    pub(crate) reference_property_guards: Vec<ReferencePropertyGuard>,
    /// Nested frames of class-like parameter checks deferred past argument evaluation.
    pub(crate) deferred_object_param_checks: Vec<DeferredObjectParamChecks>,
    /// String subjects borrowed through read-only builtin calls whose result must be detached.
    pub(crate) borrowed_string_call_operands: HashSet<ValueId>,
    /// Native reference places whose raw and canonical mutation arms have already been selected.
    pub(crate) live_native_mutation_locals: HashMap<String, PhpType>,
    pub(crate) borrowed_string_calls_enabled: bool,
    /// PHP locals whose `(string)` cast must copy: the finished frame slot frees the load.
    ///
    /// Filled after the first body lower and applied on the string-storage replay.
    /// A concrete string slot stays off this set, so the cast keeps borrowing it.
    pub(crate) owned_string_cast_locals: HashSet<String>,
    /// Locals a `(string)` cast borrowed because the slot was still a concrete string.
    pub(crate) provisional_borrowed_string_casts: HashSet<String>,
    /// Whole-body proof that an instance method cannot widen its immutable this slot.
    /// Set before body lowering and preserved across speculative snapshots.
    pub(crate) this_storage_stays_concrete: bool,
    /// Whole-body eval prescan, so aliases created before the first barrier use reloadable cells.
    pub(crate) eval_reference_snapshots: bool,
    /// Raw offset receiver reads checked against final frame storage before replay.
    pub(crate) string_offset_receivers: Vec<(Span, ValueId)>,
    /// Offset sites whose final local storage requires an independent, guarded receiver.
    /// This sealed replay proof survives speculative rollback, unlike provisional value IDs.
    pub(crate) owned_string_offset_sites: HashSet<Span>,
    pub(crate) append_update_cell_aliases: HashSet<String>,
    /// Instance properties behind `$local =& $object->property` aliases.
    ///
    /// A mixed by-reference parameter cannot receive the property's raw concrete cell. The call
    /// boundary rewrites the alias to this property place, passes a boxed temporary, and writes
    /// the temporary back through the property so PHP's typed-property coercion runs.
    pub(crate) property_ref_alias_sources: HashMap<String, Expr>,
    initialized_slots: HashSet<LocalSlotId>,
    /// PHP slots assigned by an already lowered store, including conditional stores.
    assigned_php_local_slots: HashSet<LocalSlotId>,
    pub functions: &'m HashMap<String, FunctionSig>,
    pub extern_functions: &'m HashMap<String, ExternFunctionSig>,
    pub extern_globals: &'m HashMap<String, PhpType>,
    pub callable_param_sigs: &'m HashMap<(String, String), FunctionSig>,
    pub(crate) return_alias_summaries: &'m ReturnAliasSummaries,
    pub(crate) fiber_return_sigs: &'m HashMap<String, FunctionSig>,
    pub classes: &'m HashMap<String, ClassInfo>,
    pub enums: &'m HashMap<String, EnumInfo>,
    pub interfaces: &'m HashMap<String, InterfaceInfo>,
    /// Class-like constants proven not to lead back to themselves.
    finite_constants: crate::types::checker::constant_cycles::FiniteConstants,
    pub declared_trait_names: &'m [String],
    pub declared_trait_methods:
        &'m HashMap<String, HashMap<String, crate::ir::TraitMethodInfo>>,
    pub declared_trait_properties: &'m HashMap<String, Vec<crate::parser::ast::ClassProperty>>,
    pub packed_classes: &'m HashMap<String, PackedClassInfo>,
    /// C struct layouts of the declared extern classes, read by `ptr<Class>` field accesses.
    pub extern_classes: &'m HashMap<String, ExternClassInfo>,
    /// Statically-decided access violations lowered to runtime `Error` throws,
    /// keyed by the owning body scope and the source span of the offending
    /// call/assignment.
    pub throw_access_sites: &'m HashMap<(String, Span), ThrowAccessInfo>,
    /// Authoritative checker result types for builtin calls in this source module.
    pub builtin_call_types: &'m HashMap<Span, PhpType>,
    /// Source-body generator classification for closure literals.
    pub closure_generator_spans: &'m HashSet<Span>,
    /// Argument spans bound to a declared scalar parameter, and returned expressions of a
    /// declared `string`/`float`/`bool` return, that need the runtime `TypeError` check
    /// (`CheckResult::scalar_guard_arg_sites`).
    pub scalar_guard_arg_sites: &'m HashSet<Span>,
    /// Checked property classes and write refusals before opaque calls erase flow facts.
    pub array_push_property_plans: &'m HashMap<(String, Span), crate::types::ArrayPushPropertyPlan>,
    /// Checked receiver views at property reads and method calls, scoped to the current body.
    pub member_receiver_types: &'m HashMap<(String, Span), Option<PhpType>>,
    /// Checker-proved element types at declared-array append sites, scoped to each body.
    pub array_append_element_types: &'m HashMap<(String, Span), Option<PhpType>>,
    /// Checked scalar views of values that form container elements, scoped to each body.
    pub element_value_views: &'m crate::types::ElementValueViews,
    /// Checked integer value views, separate from the physical local/reference contract.
    pub local_value_read_types: &'m crate::types::LocalValueReadTypes,
    /// Checker-authorized argument sites that may widen an ordinary local to boxed Mixed.
    pub boxed_reference_promotion_sites: &'m HashMap<(String, Span), HashSet<String>>,
    pub first_class_builtin_call_types: &'m HashMap<Span, PhpType>,
    /// Which monomorphic instantiation each generic call site resolved to, keyed by the
    /// enclosing body's loop-storage scope and the call position.
    ///
    /// Carried from the checker rather than re-derived: choosing the instantiation needs the
    /// argument TYPES, and `lower_args_with_signature` needs the callee signature before it
    /// lowers the arguments, so lowering cannot ask the question itself.
    pub generic_call_sites: &'m HashMap<(String, Span), String>,
    /// Checker-computed fixed-point storage contracts for loop-carried array locals.
    pub loop_storage_types: &'m crate::types::LoopStorageTypes,
    /// Checker-recorded `(scope, local)` pairs for `string` locals used as a `++`/`--`
    /// target. Those locals get boxed `Mixed` frame storage from their first store, so
    /// every read of the slot is already a boxed load instead of an owned string detach.
    pub string_incdec_locals: &'m HashSet<(String, String)>,
    /// Checker-recorded stores into declared scalar locals that bind like a parameter
    /// (`CheckResult::typed_scalar_store_sites`), keyed by local name and value span.
    pub typed_scalar_store_sites: &'m HashMap<(String, Span), PhpType>,
    /// Spans of the `unset()` ARGUMENTS whose local binding the CHECKER decided to kill
    /// (`CheckResult::local_bind_kill_sites`), each mapped to the SET of locals killed at that
    /// position. At one of these spans `unset_local` abandons the frame slot after releasing its
    /// value, so the next `declare_local` mints a fresh one. The checker is the single decision
    /// point: nothing here re-derives eligibility. The value is a set because synthesized nodes
    /// and clones can give different killed locals one span within a parsed source.
    pub bind_kill_sites: &'m HashMap<Span, HashSet<String>>,
    /// Checker-authorized reference detaches that preserve already lowered capture storage.
    pub ref_detach_sites: &'m HashMap<Span, HashSet<String>>,
    /// Spans of statement-form assignments the CHECKER re-bound to a fresh binding of an
    /// incompatible type (`CheckResult::local_retype_sites`), each mapped to the SET of locals
    /// re-bound at that position. Carried alongside `bind_kill_sites` so both travel together;
    /// consumed by the retype lowering.
    pub retype_sites: &'m HashMap<Span, HashSet<String>>,
    /// Spans of the statement-form assignments to a local the CHECKER marked as branch-divergently
    /// assigned (`CheckResult::mixed_storage_store_sites`), each mapped to the SET of locals boxed
    /// at that position. At one of these spans `lower_assign` declares the slot `PhpType::Mixed`
    /// BEFORE the store and stores at `Mixed`, so both dynamic outcomes live in one boxed slot.
    /// The third of the checker's local-binding decision maps, keyed and consulted exactly like the
    /// other two — the value is a set because parser-synthesized nodes and clones can give
    /// different marked locals one span within a parsed source.
    pub mixed_storage_store_sites: &'m HashMap<Span, HashSet<String>>,
    /// Ordinary stores boxed for conditional alias generations, keyed by body scope, span and name.
    pub ref_alias_mixed_storage_store_sites: &'m crate::types::RefAliasMixedStorageStoreSites,
    /// Checker-selected publication mode for plain-local reference-alias sites.
    pub ref_alias_group_decisions: &'m crate::types::RefAliasGroupDecisions,
    /// Local array writes the CHECKER promoted to hash storage because their integer key may
    /// skip a slot of a non-empty packed array (`CheckResult::sparse_key_write_sites`), each
    /// mapped to the SET of locals written at that position. Packed storage would zero-fill the
    /// gap, so the write promotes the local with `ArrayToHash` + `HashSet` instead.
    pub sparse_key_write_sites: &'m HashMap<Span, HashSet<String>>,
    /// Key-preserving sort calls whose packed receiver the CHECKER retyped as an int-keyed hash
    /// (`CheckResult::array_layout_change_sites`), each mapped to the locals sharing that cell.
    /// Lowering promotes the list with `ArrayToHash` at exactly these calls.
    pub array_layout_change_sites: &'m HashMap<Span, HashSet<String>>,
    /// Typed scalar packed locals the checker kept typed under keys that may skip a slot, and the
    /// whole-value reads it typed `array<mixed>` (`CheckResult::promotable_arrays`). Their element
    /// writes and appends carry `Immediate::PromotableArray`; those reads lower through the
    /// kind-aware `ArrayToMixed` view.
    pub promotable_arrays: &'m crate::types::PromotableArrays,
    /// Function-like scope key paired with loop spans for storage-contract lookup.
    pub loop_storage_scope: String,
    /// Locals participating in a conditional-depth reference rebind (targets and sources of
    /// `LegacyConditional` decisions in this body scope). Their cell identity would otherwise
    /// be path-dependent while slot metadata is whole-frame, so every path must agree on a
    /// boxed representation (see `force_boxed_ref_cell`).
    pub conditional_rebind_locals: HashSet<String>,
    /// Members of alias components that hold a by-reference parameter or capture. Those cells
    /// belong to the caller and keep the representation the caller compiled, so no boxing
    /// path may touch them (see the constructor's component computation).
    pub caller_owned_component_locals: HashSet<String>,
    pub constants: HashMap<String, (ExprKind, PhpType)>,
    pub top_level_env: TypeEnv,
    pub current_class: Option<String>,
    pub loop_stack: Vec<LoopFrame>,
    /// The deferred `break`/`continue` edges into each enclosing join point, innermost last,
    /// keyed by the join block: a `switch` exit, and the exit and latch of a loop whose body
    /// jumps (see `stmt::conditionals::LoopJumpJoins`). Each join reconciles every edge's facts
    /// instead of keeping whichever path was lowered last.
    pub(crate) join_edge_arms: Vec<(BlockId, Vec<IfArmExit>)>,
    /// Locals each enclosing loop assigns a value that may still be the missing-string
    /// sentinel. A cast inside the loop must see those stores even when they are lowered
    /// later in the body, because the back-edge runs them before the next iteration.
    /// A `string` parameter is absent unless such a store actually reaches it.
    pub loop_carried_missing_strings: Vec<HashSet<String>>,
    pub finally_stack: Vec<FinallyFrame>,
    /// Loop-stack depth at each active `try` handler push; see
    /// `LoweringContext::loops_a_throw_would_leave`.
    pub try_loop_depths: Vec<usize>,
    /// Exceptions a finalizer took from the in-flight cell and has not rethrown yet: the hidden
    /// temp holding each, and the loop-stack and finally-stack depths its `finally` copy began
    /// at. A jump that leaves the copy DISCARDS the exception, so `control_exit` releases it
    /// there — see `stmt::exceptions::lower_catch_dispatch_with_finally`.
    pub taken_finally_exceptions: Vec<(String, usize, usize)>,
    /// Loop-stack indices whose cleanup the CURRENT exit path already emitted, so no later step
    /// of the same path — an enclosing `finally` lowered inline, with its own exit — emits it
    /// again. Loops inside a `finally` copy are cleaned before its exception is discarded; see
    /// `stmt::control_exit::release_taken_exceptions`, the only writer.
    pub exit_cleaned_loops: Vec<usize>,
    static_callable_locals: HashMap<String, StaticCallableBinding>,
    /// Per-local mutation generations used to distinguish a control-flow fact clear from an
    /// actual reassignment while lowering a try/catch region.
    static_callable_local_epochs: HashMap<String, u64>,
    /// Program-global names directly reachable from each statically declared function.
    function_global_names: HashMap<String, Option<HashSet<String>>>,
    reflection_class_locals: HashMap<String, String>,
    reflection_function_locals: HashMap<String, String>,
    reflection_property_locals: HashMap<String, (String, String)>,
    reflection_method_locals: HashMap<String, (String, String)>,
    reflection_arg_array_locals: HashMap<String, Vec<Expr>>,
    fiber_start_sigs: HashMap<String, FunctionSig>,
    ref_bound_locals: HashSet<String>,
    /// Locals widened to the inline tagged cell a `?int &$v` parameter reads. Their frame slot
    /// stays that cell for the rest of the body; a store of another storage class is refused
    /// rather than widening it behind the callee's 16-byte write.
    tagged_ref_locals: HashSet<String>,
    /// Alias-group root for every reference-bound local (`$r = &$c` shares one cell).
    ref_alias_groups: HashMap<String, String>,
    /// Array locals that may contain invoker reference markers, including copies of a
    /// by-reference variadic collector. Their string-key writes must use the storage-aware
    /// writer instead of consuming the container through indexed-to-hash promotion.
    reference_marker_array_locals: HashSet<String>,
    /// Reference-bound locals whose cell address points INSIDE another allocation, currently
    /// an indexed-array element slot. `__rt_reference_cell_owner` deliberately answers zero for
    /// such an address, so the alias can never transfer an owner and must not escape the frame
    /// that keeps the container alive.
    borrowed_element_ref_locals: HashSet<String>,
    ref_cell_owner_locals: HashMap<String, LocalSlotId>,
    /// Era-sequential payload overrides for names that were TRUE REBOUND onto a different
    /// ref-cell. Whole-frame slot metadata cannot express a rebind: the monotonic widening a
    /// rebind applies keeps the abandoned era's type, while the name now points at a
    /// different cell. Emission-time type queries (`ref_cell_store_type`) read this table
    /// first so a post-rebind store compiles against the cell the name points at NOW, without
    /// retyping whole-frame metadata that the earlier eras' lowering still reads (a
    /// whole-frame payload retype measurably corrupted pre-rebind stores and promotions:
    /// Greptile P1 "Rebinding damages earlier alias values", SHA 3d84dc5ef6).
    ///
    /// Only true rebinds and re-shaped cells record an entry — first-time aliases, binds and
    /// promotions leave the metadata query in charge, which reads the fresh slot and owner
    /// they declare exactly like clean main. `ref_cell_governing` below tracks which promoted
    /// slot shapes each cell so `set_local_type_impl` propagates a widening to every name
    /// still bound to the re-shaped cell (an alias formed before a rebind keeps pointing at
    /// it).
    ref_cell_bindings: HashMap<String, PhpType>,
    /// Promoted frame slot whose FINAL metadata shapes the ref-cell each name currently
    /// binds (see `ref_cell_bindings`). Widening that slot re-shapes the cell whole-frame at
    /// codegen, so `set_local_type_impl` propagates the widening to every name bound to it.
    /// Names bound to an external cell (transferred property/element/call-result cell,
    /// incoming by-reference parameter) have no entry.
    ref_cell_governing: HashMap<String, LocalSlotId>,
    /// Payload type each boxed ref-cell value load (`Op::LoadRefCellValue`) snapshotted when
    /// it was emitted, keyed by the load's result. A consumer that must read the SNAPSHOT
    /// rather than the cell again (a call argument materialized after later arguments ran)
    /// unboxes the box with this type: named arguments evaluate in source order, so the
    /// cell's current value and current payload type can both describe a later write.
    ref_cell_value_load_payloads: HashMap<ValueId, PhpType>,
    /// (`Array` of a non-Mixed element type), so the runtime key is always an
    /// integer even though `Op::IterCurrentKey` lowers it as Mixed. Used by
    /// `lower_array_assign` to avoid promoting a `$dst[$key] = ...` write to the
    /// hash path (and coercing the key to int) for these int-valued keys, while
    /// still promoting for keys that may be strings (generic `Array(Mixed)`,
    /// `AssocArray`, `Mixed`, `Union` sources).
    foreach_int_key_locals: HashSet<String>,
    /// Joined storage representation conversions observed while lowering this function.
    array_conversions: HashMap<String, PhpType>,
    /// Whether the current statement lowering is a disposable discovery pass.
    speculating: bool,
    /// While set, the next array read lowers without the missing-key warning (the bucket read of
    /// a fallen-open nested append, which PHP auto-vivifies silently). That read clears it, so
    /// its receiver and key still warn.
    quiet_array_reads: bool,
    pub return_type: IrType,
    pub return_php_type: PhpType,
    /// `true` when the function SOURCE declares a return type, as opposed to one inferred
    /// from the body. Only a declared boundary carries PHP's coercive-mode verification
    /// (TypeError on a non-coercible runtime value); an inferred return must never throw.
    pub return_type_is_declared: bool,
    /// `true` when the function/closure being lowered returns by reference (`function &f()`),
    /// so a `return $obj->prop` yields the property's ref-cell pointer instead of a value copy.
    pub by_ref_return: bool,
    pub in_main: bool,
    pub all_global_var_names: HashSet<String>,
    /// Literal `$GLOBALS['name']` write targets collected from this body, used to decide
    /// whether a function-scope read addresses program-global storage or PHP's missing-key
    /// warning path.
    pub global_write_names: HashSet<String>,
    /// `true` when lowering for a `--web` compile. Gates whether a bare
    /// request-superglobal name (`$_SERVER`/`$_SESSION`/…) is trusted to
    /// resolve to the fixed `AssocArray{Str, Mixed}` type: only `--web`
    /// builds pre-initialize that shared global storage, so a CLI build must
    /// fall back to the ordinary local/top-level type lookup (typically
    /// `Mixed`) instead of assuming a live Hash pointer. See `global_alias_type`.
    pub web: bool,
    owner_name: String,
    closures: Vec<Function>,
    pending_static_callable_result: Option<StaticCallableBinding>,
    closure_counter: usize,
    hidden_temp_counter: usize,
    /// Maps captured call values to their active exception-cleanup tokens.
    argument_guards: HashMap<ValueId, ValueId>,
    /// Pending call scopes order capture cleanup by PHP parameter position.
    argument_guard_scopes: Vec<Vec<(usize, ValueId)>>,
    /// Set while a container write BORROWS its value operand — the reference belongs to a
    /// hidden temporary that outlives the write. See `with_borrowed_write_operand`.
    write_operand_is_borrowed: bool,
    /// Set while lowering the receiver of an element read, `isset` or `??`: a promotable local
    /// read there feeds a heap-kind-dispatching element op, never the `array<mixed>` view.
    promotable_view_suppressed: bool,
    eval_barrier_active: bool,
    /// Variable reads on active null-probe spines; indices, names and call arguments stay normal.
    quiet_undefined_reads: Vec<Option<(String, Span)>>,
    eval_executed: bool,
    consuming_string_append_enabled: bool,
    eval_scope_read_param: Option<String>,
    eval_scope_read_names: HashSet<String>,
    eval_scope_write_names: HashSet<String>,
    eval_scope_flush_names: BTreeSet<String>,
    /// Call spans whose arguments were proved `int|float` for a known closure.
    ///
    /// The proof is per span. A later call of the same local with an unproved
    /// argument does not inherit it.
    pub(crate) numeric_closure_sites: HashSet<Span>,
    /// Locals read or written by an admitted numeric proof.
    pub(crate) numeric_tracked_locals: HashSet<String>,
    /// Named storage epochs whose frame slot must be Mixed from the first store.
    ///
    /// Set on replay when a closure proof or numeric backedge requires stable runtime tags.
    /// Ordinals keep an unset/rebound variable independent from its old storage.
    /// This map fixes storage only; fast arithmetic needs its own numeric-domain proof.
    pub(crate) final_mixed_locals: HashMap<String, HashSet<usize>>,
    /// Explicit integer local declarations whose arithmetic writes are integer sinks.
    pub(crate) integer_local_declarations: HashSet<String>,
    /// Names whose conditional declarations prevent a path-independent integer write contract.
    pub(crate) conditional_local_declarations: HashSet<String>,
    /// When set, loop facts reuse `numeric_closure_sites` instead of seeding
    /// another proof from the now-Mixed slots.
    pub(crate) numeric_proof_sealed: bool,
    /// Named storage epochs of counters whose checked-arithmetic seed (`$j = $i + 1`) the
    /// numeric storage proof showed always fits an integer, keyed like `final_mixed_locals`.
    ///
    /// Set on replay only (`numeric_storage::lower_body`); `lower_assign` then records such a seed
    /// as `int`, so the loop reads the counter exactly as after a `$j = 0` seed.
    pub(crate) int_seed_bindings: HashMap<String, HashSet<usize>>,
    /// Locals bound to a pointer by-reference parameter, checked against their final frame
    /// storage once the body is lowered (`refuse_pointer_reference_bindings`).
    pointer_reference_bindings: Vec<PointerReferenceBinding>,
    /// Locals bound to a typed by-reference parameter, checked the same way
    /// (`refuse_boxed_typed_reference_bindings`).
    pub(crate) typed_reference_bindings: Vec<super::reference_storage::TypedReferenceBinding>,
    source_path: Option<String>,
    /// PHP-visible labels of closures lowered from this body, keyed by their EIR symbol name.
    closure_display_names: HashMap<String, String>,
}

impl<'m, 'f> LoweringContext<'m, 'f> {
    /// Creates a lowering context over one function builder and shared module data.
    pub(crate) fn new(
        builder: Builder<'f>,
        data: &'m mut DataPool,
        env: TypeEnv,
        functions: &'m HashMap<String, FunctionSig>,
        extern_functions: &'m HashMap<String, ExternFunctionSig>,
        extern_globals: &'m HashMap<String, PhpType>,
        callable_param_sigs: &'m HashMap<(String, String), FunctionSig>,
        return_alias_summaries: &'m ReturnAliasSummaries,
        fiber_return_sigs: &'m HashMap<String, FunctionSig>,
        classes: &'m HashMap<String, ClassInfo>,
        enums: &'m HashMap<String, EnumInfo>,
        interfaces: &'m HashMap<String, InterfaceInfo>,
        declared_trait_names: &'m [String],
        declared_trait_methods: &'m HashMap<String, HashMap<String, crate::ir::TraitMethodInfo>>,
        declared_trait_properties: &'m HashMap<String, Vec<crate::parser::ast::ClassProperty>>,
        packed_classes: &'m HashMap<String, PackedClassInfo>,
        extern_classes: &'m HashMap<String, ExternClassInfo>,
        throw_access_sites: &'m HashMap<(String, Span), ThrowAccessInfo>,
        builtin_call_types: &'m HashMap<Span, PhpType>,
        closure_generator_spans: &'m HashSet<Span>,
        scalar_guard_arg_sites: &'m HashSet<Span>,
        array_push_property_plans: &'m HashMap<(String, Span), crate::types::ArrayPushPropertyPlan>,
        member_receiver_types: &'m HashMap<(String, Span), Option<PhpType>>,
        array_append_element_types: &'m HashMap<(String, Span), Option<PhpType>>,
        element_value_views: &'m crate::types::ElementValueViews,
        local_value_read_types: &'m crate::types::LocalValueReadTypes,
        boxed_reference_promotion_sites: &'m HashMap<(String, Span), HashSet<String>>,
        first_class_builtin_call_types: &'m HashMap<Span, PhpType>,
        generic_call_sites: &'m HashMap<(String, Span), String>,
        loop_storage_types: &'m crate::types::LoopStorageTypes,
        string_incdec_locals: &'m HashSet<(String, String)>,
        typed_scalar_store_sites: &'m HashMap<(String, Span), PhpType>,
        bind_kill_sites: &'m HashMap<Span, HashSet<String>>,
        ref_detach_sites: &'m HashMap<Span, HashSet<String>>,
        retype_sites: &'m HashMap<Span, HashSet<String>>,
        mixed_storage_store_sites: &'m HashMap<Span, HashSet<String>>,
        ref_alias_mixed_storage_store_sites: &'m crate::types::RefAliasMixedStorageStoreSites,
        ref_alias_group_decisions: &'m crate::types::RefAliasGroupDecisions,
        sparse_key_write_sites: &'m HashMap<Span, HashSet<String>>,
        array_layout_change_sites: &'m HashMap<Span, HashSet<String>>,
        promotable_arrays: &'m crate::types::PromotableArrays,
        loop_storage_scope: String,
        constants: &'m HashMap<String, (ExprKind, PhpType)>,
        top_level_env: TypeEnv,
        current_class: Option<String>,
        owner_name: String,
        return_php_type: PhpType,
        in_main: bool,
        all_global_var_names: HashSet<String>,
        global_write_names: HashSet<String>,
        source_path: Option<String>,
        web: bool,
    ) -> Self {
        // All decision maps are keyed BY SPAN and consulted at every `unset` argument and every
        // assignment. `Span::dummy()` identifies no node, so a decision filed under it would
        // answer for every compiler-generated node at once — abandoning a binding at each of the
        // hundreds of dummy-span assignments the synthetic-class and PDO/mysqli/curl preludes
        // contain. The checker refuses to record one (`Span::identifies_a_node`); this is the
        // cheap whole-map restatement of that invariant, and the consult sites re-check it.
        debug_assert!(
            !bind_kill_sites.contains_key(&Span::dummy()),
            "a local-binding kill was recorded at a span that names no node",
        );
        debug_assert!(
            !ref_detach_sites.contains_key(&Span::dummy()),
            "a reference detach was recorded at a span that names no node",
        );
        debug_assert!(
            !retype_sites.contains_key(&Span::dummy()),
            "a local-binding retype was recorded at a span that names no node",
        );
        debug_assert!(
            !mixed_storage_store_sites.contains_key(&Span::dummy()),
            "a mixed-storage store site was recorded at a span that names no node",
        );
        debug_assert!(
            !ref_alias_mixed_storage_store_sites
                .iter()
                .any(|(_, span, _)| *span == Span::dummy()),
            "a conditional alias store site was recorded at a span that names no node",
        );
        // By-reference parameters and captures hold the CALLER's cell: their storage keeps the
        // representation the caller compiled. Any alias component holding one of them cannot
        // be boxed at all — boxing its frame-owned members would compile a boxed store
        // against the caller's raw cell on the paths where a shared name points there
        // (measured segfault — boxed store prologue dereferencing a raw int cell's payload
        // word as a pointer). Compute every member of such a component up front, from this
        // scope's alias decisions, so every boxing path (the conditional-rebind mark set,
        // the null-initialized group promotion, the mismatched-store widening) can stay out
        // of them; those components keep the legacy lowering, which clean main runs
        // correctly.
        let mut caller_owned_ref_locals: HashSet<String> = builder
            .function()
            .params
            .iter()
            .filter(|parameter| parameter.by_ref)
            .map(|parameter| parameter.name.clone())
            .collect();
        // By-reference closure captures belong to the enclosing frame too, but
        // `function().params` never lists them — take them from the scan export
        // (review R13 deepseek F-1: the multi-call conditional-rebind-onto-capture
        // shape segfaulted where clean main exits 0).
        caller_owned_ref_locals.extend(
            ref_alias_group_decisions
                .by_ref_capture_locals
                .iter()
                .filter(|(scope, _)| scope == &loop_storage_scope)
                .map(|(_, name)| name.clone()),
        );
        let mut component_parent: HashMap<String, String> = HashMap::new();
        for ((scope, _, target, source), _) in ref_alias_group_decisions.decisions.iter() {
            if scope != &loop_storage_scope {
                continue;
            }
            component_parent
                .entry(target.clone())
                .or_insert_with(|| target.clone());
            component_parent
                .entry(source.clone())
                .or_insert_with(|| source.clone());
        }
        /// Returns the representative root of `name`'s alias component, following `parent`
        /// links until the name maps to itself.
        fn component_root(parent: &HashMap<String, String>, name: &str) -> String {
            let mut root = name.to_string();
            while let Some(next) = parent.get(&root) {
                if next == &root {
                    break;
                }
                root = next.clone();
            }
            root
        }
        for ((scope, _, target, source), _) in ref_alias_group_decisions.decisions.iter() {
            if scope != &loop_storage_scope {
                continue;
            }
            let target_root = component_root(&component_parent, target);
            let source_root = component_root(&component_parent, source);
            if target_root != source_root {
                component_parent.insert(target_root, source_root);
            }
        }
        let mut caller_owned_component_locals: HashSet<String> = HashSet::new();
        {
            let mut component_members: HashMap<String, Vec<String>> = HashMap::new();
            for name in component_parent.keys() {
                let root = component_root(&component_parent, name);
                component_members.entry(root).or_default().push(name.clone());
            }
            for members in component_members.values() {
                if members.iter().any(|name| caller_owned_ref_locals.contains(name)) {
                    caller_owned_component_locals.extend(members.iter().cloned());
                }
            }
        }
        let return_type = return_ir_type(&return_php_type);
        Self {
            builder,
            data,
            local_slots: HashMap::new(),
            local_kinds: HashMap::new(),
            local_types: env,
            finite_constants: Default::default(),
            initialized_slots: HashSet::new(),
            assigned_php_local_slots: HashSet::new(),
            functions,
            extern_functions,
            extern_globals,
            callable_param_sigs,
            return_alias_summaries,
            fiber_return_sigs,
            classes,
            enums,
            interfaces,
            declared_trait_names,
            declared_trait_methods,
            declared_trait_properties,
            packed_classes,
            extern_classes,
            throw_access_sites,
            builtin_call_types,
            closure_generator_spans,
            scalar_guard_arg_sites,
            array_push_property_plans,
            member_receiver_types,
            array_append_element_types,
            element_value_views,
            local_value_read_types,
            boxed_reference_promotion_sites,
            first_class_builtin_call_types,
            generic_call_sites,
            loop_storage_types,
            string_incdec_locals,
            typed_scalar_store_sites,
            bind_kill_sites,
            ref_detach_sites,
            retype_sites,
            mixed_storage_store_sites,
            ref_alias_mixed_storage_store_sites,
            ref_alias_group_decisions,
            sparse_key_write_sites,
            array_layout_change_sites,
            promotable_arrays,
            conditional_rebind_locals: {
                // Targets and sources of conditional-depth rebinds, closed transitively over
                // every recorded alias site of this body scope: anyone sharing a cell with a
                // marked local must hold the same boxed representation on every path, since
                // slot metadata is whole-frame while a conditional rebind makes the cell
                // identity path-dependent. The seed is restricted to LegacyConditional sites
                // whose target already participates in another alias site — a true rebind of
                // an already-bound name; a first-time alias formed inside a loop or arm keeps
                // its concrete representation, which already matches its cell on every path
                // where the cell exists.
                let mut site_counts: HashMap<String, usize> = HashMap::new();
                for ((scope, _, target, source), _) in ref_alias_group_decisions.decisions.iter() {
                    if scope != &loop_storage_scope {
                        continue;
                    }
                    *site_counts.entry(target.clone()).or_default() += 1;
                    *site_counts.entry(source.clone()).or_default() += 1;
                }
                let mut marked: HashSet<String> = ref_alias_group_decisions
                    .decisions
                    .iter()
                    .filter(|((scope, _, target, _), decision)| {
                        if scope != &loop_storage_scope {
                            return false;
                        }
                        match **decision {
                            // A true rebind of an already-bound name (target on >= 2 sites).
                            crate::types::RefAliasGroupDecision::LegacyConditional => {
                                site_counts.get(target).copied().unwrap_or(0) >= 2
                            }
                            // A generation the checker boxes (conditional writes, or a
                            // numeric Int/Float span across its members) needs its cells
                            // boxed from the first store so the whole frame agrees on one
                            // representation.
                            crate::types::RefAliasGroupDecision::PublishConditional => true,
                            _ => false,
                        }
                    })
                    .flat_map(|((_, _, target, source), _)| [target.clone(), source.clone()])
                    .collect();
                loop {
                    let mut grew = false;
                    for ((scope, _, target, source), _) in ref_alias_group_decisions.decisions.iter() {
                        if scope != &loop_storage_scope {
                            continue;
                        }
                        if marked.contains(target) && marked.insert(source.clone()) {
                            grew = true;
                        }
                        if marked.contains(source) && marked.insert(target.clone()) {
                            grew = true;
                        }
                    }
                    if !grew {
                        break;
                    }
                }
                // Components holding a name the checker refuses to box because it is
                // passed by reference to a callee keep the legacy lowering too: the
                // checker types those names concretely, so force-boxing them would make
                // a typed by-reference callee read the box pointer as the payload
                // (measured int(4517970904) where PHP and clean main print int(1), and
                // a segfault on the writing variant where both print int(42) — review
                // R10 GLM F-1, reproduced on the exact head). The checker keeps the
                // whole generation Legacy when any member is passed by reference, so
                // the whole component stays out of the force-box set.
                let mut passed_by_ref_component_locals: HashSet<String> = HashSet::new();
                let mut static_component_locals: HashSet<String> = HashSet::new();
                let mut foreign_cell_component_locals: HashSet<String> = HashSet::new();
                {
                    let mut component_members: HashMap<String, Vec<String>> = HashMap::new();
                    for name in component_parent.keys() {
                        let root = component_root(&component_parent, name);
                        component_members.entry(root).or_default().push(name.clone());
                    }
                    for members in component_members.values() {
                        if members.iter().any(|name| {
                            ref_alias_group_decisions
                                .passed_by_ref_locals
                                .contains(&(loop_storage_scope.clone(), name.clone()))
                        }) {
                            passed_by_ref_component_locals.extend(members.iter().cloned());
                        }
                        // Static locals likewise (review R12 GLM F-1): the static's slot
                        // outlives the call and keeps its declared representation, so
                        // force-boxing would widen it to Mixed while init_static_local
                        // still stores the raw payload (measured segfault).
                        if members.iter().any(|name| {
                            ref_alias_group_decisions
                                .static_locals
                                .contains(&(loop_storage_scope.clone(), name.clone()))
                        }) {
                            static_component_locals.extend(members.iter().cloned());
                        }
                        // Foreign-cell-bound names likewise (review R13 GLM F-1): the cell
                        // belongs to another owner (property, static property, by-ref call
                        // return) and keeps its raw representation, so force-boxing the
                        // component would compile a boxed store against the foreign raw
                        // cell (measured segfault exit 139 where PHP and clean main exit 0).
                        if members.iter().any(|name| {
                            ref_alias_group_decisions
                                .foreign_cell_locals
                                .contains(&(loop_storage_scope.clone(), name.clone()))
                        }) {
                            foreign_cell_component_locals.extend(members.iter().cloned());
                        }
                    }
                }
                // Components holding a by-reference parameter or capture were computed up front
                // (see `caller_owned_component_locals`): they keep the legacy lowering, which
                // clean main runs correctly, so no boxing path may touch their members.
                marked.retain(|name| {
                    !caller_owned_component_locals.contains(name)
                        && !passed_by_ref_component_locals.contains(name)
                        && !static_component_locals.contains(name)
                        && !foreign_cell_component_locals.contains(name)
                });
                marked
            },
            caller_owned_component_locals,
            loop_storage_scope,
            constants: constants.clone(),
            top_level_env,
            current_class,
            loop_stack: Vec::new(),
            join_edge_arms: Vec::new(),
            loop_carried_missing_strings: Vec::new(),
            finally_stack: Vec::new(),
            try_loop_depths: Vec::new(),
            taken_finally_exceptions: Vec::new(),
            exit_cleaned_loops: Vec::new(),
            static_callable_locals: HashMap::new(),
            static_callable_local_epochs: HashMap::new(),
            function_global_names: HashMap::new(),
            reflection_class_locals: HashMap::new(),
            reflection_function_locals: HashMap::new(),
            reflection_property_locals: HashMap::new(),
            reflection_method_locals: HashMap::new(),
            reflection_arg_array_locals: HashMap::new(),
            fiber_start_sigs: HashMap::new(),
            ref_bound_locals: HashSet::new(),
            tagged_ref_locals: HashSet::new(),
            ref_alias_groups: HashMap::new(),
            reference_marker_array_locals: HashSet::new(),
            borrowed_element_ref_locals: HashSet::new(),
            ref_cell_owner_locals: HashMap::new(),
            ref_cell_bindings: HashMap::new(),
            ref_cell_governing: HashMap::new(),
            ref_cell_value_load_payloads: HashMap::new(),
            foreach_int_key_locals: HashSet::new(),
            array_conversions: HashMap::new(),
            speculating: false,
            quiet_array_reads: false,
            return_type,
            return_php_type,
            return_type_is_declared: false,
            by_ref_return: false,
            in_main,
            all_global_var_names,
            global_write_names,
            web,
            owner_name,
            closures: Vec::new(),
            pending_static_callable_result: None,
            closure_counter: 0,
            hidden_temp_counter: 0,
            expression_depth: 0,
            reference_call_context: None,
            scoped_write_scopes: Vec::new(),
            taken_owned_temp_values: HashSet::new(),
            call_argument_evaluation_scopes: Vec::new(),
            reference_property_guards: Vec::new(),
            deferred_object_param_checks: Vec::new(),
            borrowed_string_call_operands: HashSet::new(),
            live_native_mutation_locals: HashMap::new(),
            string_offset_receivers: Vec::new(),
            owned_string_offset_sites: HashSet::new(),
            borrowed_string_calls_enabled: true,
            owned_string_cast_locals: HashSet::new(),
            provisional_borrowed_string_casts: HashSet::new(),
            this_storage_stays_concrete: false,
            eval_reference_snapshots: false,
            append_update_cell_aliases: HashSet::new(),
            property_ref_alias_sources: HashMap::new(),
            argument_guards: HashMap::new(),
            argument_guard_scopes: Vec::new(),
            write_operand_is_borrowed: false,
            promotable_view_suppressed: false,
            eval_barrier_active: false,
            quiet_undefined_reads: Vec::new(),
            eval_executed: false,
            consuming_string_append_enabled: true,
            eval_scope_read_param: None,
            eval_scope_read_names: HashSet::new(),
            eval_scope_write_names: HashSet::new(),
            eval_scope_flush_names: BTreeSet::new(),
            numeric_closure_sites: HashSet::new(),
            numeric_tracked_locals: HashSet::new(),
            final_mixed_locals: HashMap::new(),
            integer_local_declarations: HashSet::new(),
            conditional_local_declarations: HashSet::new(),
            numeric_proof_sealed: false,
            int_seed_bindings: HashMap::new(),
            pointer_reference_bindings: Vec::new(),
            typed_reference_bindings: Vec::new(),
            call_description: None,
            call_guard_dispatch: None,
            reflected_invoke_call_span: None,
            caller_argument_strict_types: None,
            call_site_span: None,
            implicit_int_local: None,
            pending_receiver_layout: None,
            scalar_guard_deferral: None,
            scalar_guards_unrecorded: false,
            pipe_guard_arg_span: None,
            source_path,
            closure_display_names: HashMap::new(),
        }
    }

    /// Captures every mutable field touched by speculative statement lowering.
    pub(crate) fn snapshot(&self) -> LoweringSnapshot {
        LoweringSnapshot {
            function: self.builder.snapshot_function(),
            insertion_block: self.builder.insertion_block(),
            data: DataPoolLengths::capture(self.data),
            local_slots: self.local_slots.clone(),
            local_kinds: self.local_kinds.clone(),
            local_types: self.local_types.clone(),
            initialized_slots: self.initialized_slots.clone(),
            assigned_php_local_slots: self.assigned_php_local_slots.clone(),
            constants: self.constants.clone(),
            loop_stack: self.loop_stack.clone(),
            join_edge_arms: self.join_edge_arms.clone(),
            loop_carried_missing_strings: self.loop_carried_missing_strings.clone(),
            finally_stack: self.finally_stack.clone(),
            try_loop_depths: self.try_loop_depths.clone(),
            static_callable_locals: self.static_callable_locals.clone(),
            static_callable_local_epochs: self.static_callable_local_epochs.clone(),
            reflection_class_locals: self.reflection_class_locals.clone(),
            reflection_function_locals: self.reflection_function_locals.clone(),
            reflection_property_locals: self.reflection_property_locals.clone(),
            reflection_method_locals: self.reflection_method_locals.clone(),
            reflection_arg_array_locals: self.reflection_arg_array_locals.clone(),
            fiber_start_sigs: self.fiber_start_sigs.clone(),
            ref_bound_locals: self.ref_bound_locals.clone(),
            tagged_ref_locals: self.tagged_ref_locals.clone(),
            ref_alias_groups: self.ref_alias_groups.clone(),
            reference_marker_array_locals: self.reference_marker_array_locals.clone(),
            borrowed_element_ref_locals: self.borrowed_element_ref_locals.clone(),
            ref_cell_owner_locals: self.ref_cell_owner_locals.clone(),
            ref_cell_bindings: self.ref_cell_bindings.clone(),
            ref_cell_governing: self.ref_cell_governing.clone(),
            foreach_int_key_locals: self.foreach_int_key_locals.clone(),
            array_conversions: self.array_conversions.clone(),
            speculating: self.speculating,
            closure_count: self.closures.len(),
            pending_static_callable_result: self.pending_static_callable_result.clone(),
            closure_counter: self.closure_counter,
            hidden_temp_counter: self.hidden_temp_counter,
            expression_depth: self.expression_depth,
            reference_call_context: self.reference_call_context.clone(),
            // Refusals recorded by a speculative region must not outlive it: the region is
            // always lowered again for real, and that pass records its refusals again.
            refusals: crate::ir_lower::diagnostics::mark(),
            scoped_write_scopes: self.scoped_write_scopes.clone(),
            taken_owned_temp_values: self.taken_owned_temp_values.clone(),
            call_argument_evaluation_scopes: self.call_argument_evaluation_scopes.clone(),
            deferred_object_param_checks: self.deferred_object_param_checks.clone(),
            borrowed_string_call_operands: self.borrowed_string_call_operands.clone(),
            live_native_mutation_locals: self.live_native_mutation_locals.clone(),
            string_offset_receivers: self.string_offset_receivers.clone(),
            borrowed_string_calls_enabled: self.borrowed_string_calls_enabled,
            owned_string_cast_locals: self.owned_string_cast_locals.clone(),
            provisional_borrowed_string_casts: self.provisional_borrowed_string_casts.clone(),
            append_update_cell_aliases: self.append_update_cell_aliases.clone(),
            property_ref_alias_sources: self.property_ref_alias_sources.clone(),
            argument_guards: self.argument_guards.clone(),
            argument_guard_scopes: self.argument_guard_scopes.clone(),
            eval_barrier_active: self.eval_barrier_active,
            quiet_undefined_reads: self.quiet_undefined_reads.clone(),
            eval_executed: self.eval_executed,
            consuming_string_append_enabled: self.consuming_string_append_enabled,
            eval_scope_read_param: self.eval_scope_read_param.clone(),
            eval_scope_read_names: self.eval_scope_read_names.clone(),
            eval_scope_write_names: self.eval_scope_write_names.clone(),
            eval_scope_flush_names: self.eval_scope_flush_names.clone(),
            numeric_closure_sites: self.numeric_closure_sites.clone(),
            numeric_tracked_locals: self.numeric_tracked_locals.clone(),
            final_mixed_locals: self.final_mixed_locals.clone(),
            integer_local_declarations: self.integer_local_declarations.clone(),
            conditional_local_declarations: self.conditional_local_declarations.clone(),
            numeric_proof_sealed: self.numeric_proof_sealed,
            pointer_reference_bindings: self.pointer_reference_bindings.len(),
            typed_reference_bindings: self.typed_reference_bindings.len(),
        }
    }

    /// Records that a `try` handler is now active, with the loops it encloses.
    pub(crate) fn push_try_loop_depth(&mut self) {
        let depth = self.loop_stack.len();
        self.try_loop_depths.push(depth);
    }

    /// Records locals this loop assigns a missing-string sentinel, for casts lowered
    /// earlier in the body than the store.
    pub(crate) fn push_loop_carried_missing_strings(&mut self, names: HashSet<String>) {
        self.loop_carried_missing_strings.push(names);
    }

    /// Drops the missing-string names recorded for the loop that just finished lowering.
    pub(crate) fn pop_loop_carried_missing_strings(&mut self) {
        self.loop_carried_missing_strings.pop();
    }

    /// Returns whether an enclosing loop assigns `name` a value that may be the sentinel.
    ///
    /// Copy-on-write shadows keep the PHP name with a `#cow` suffix. The loop scan records
    /// the source name, so the suffix is ignored here.
    pub(crate) fn loop_assigns_missing_string(&self, name: &str) -> bool {
        let name = name.strip_suffix("#cow").unwrap_or(name);
        self.loop_carried_missing_strings
            .iter()
            .any(|names| names.contains(name))
    }

    /// Returns whether a `try` handler in this function is active where lowering is now.
    pub(crate) fn has_active_try_handler(&self) -> bool {
        !self.try_loop_depths.is_empty()
    }

    /// Drops the innermost active `try` handler's record.
    pub(crate) fn pop_try_loop_depth(&mut self) {
        self.try_loop_depths.pop();
    }

    /// Returns how many loop frames a throw raised here would actually LEAVE.
    ///
    /// A throw caught by a `try` INSIDE a loop does not leave that loop: control resumes in the
    /// catch and the loop keeps running, so releasing what the loop holds would free the storage
    /// it is still iterating and release it a second time on normal termination. Only the loops
    /// opened INSIDE the innermost active `try` are left behind (issue #690).
    ///
    /// With no `try` active, a throw leaves every loop -- it is on its way out of the function.
    pub(crate) fn loops_a_throw_would_leave(&self) -> usize {
        let innermost_try = self.try_loop_depths.last().copied().unwrap_or(0);
        self.loop_stack.len().saturating_sub(innermost_try)
    }

    /// Restores state captured before a discarded speculative lowering.
    pub(crate) fn restore(&mut self, snapshot: LoweringSnapshot) {
        self.builder.restore_function(snapshot.function);
        self.builder.restore_insertion_cursor(snapshot.insertion_block);
        snapshot.data.truncate(self.data);
        self.local_slots = snapshot.local_slots;
        self.local_kinds = snapshot.local_kinds;
        self.local_types = snapshot.local_types;
        self.initialized_slots = snapshot.initialized_slots;
        self.assigned_php_local_slots = snapshot.assigned_php_local_slots;
        self.constants = snapshot.constants;
        self.loop_stack = snapshot.loop_stack;
        self.join_edge_arms = snapshot.join_edge_arms;
        self.loop_carried_missing_strings = snapshot.loop_carried_missing_strings;
        self.finally_stack = snapshot.finally_stack;
        self.try_loop_depths = snapshot.try_loop_depths;
        self.static_callable_locals = snapshot.static_callable_locals;
        self.static_callable_local_epochs = snapshot.static_callable_local_epochs;
        self.reflection_class_locals = snapshot.reflection_class_locals;
        self.reflection_function_locals = snapshot.reflection_function_locals;
        self.reflection_property_locals = snapshot.reflection_property_locals;
        self.reflection_method_locals = snapshot.reflection_method_locals;
        self.reflection_arg_array_locals = snapshot.reflection_arg_array_locals;
        self.fiber_start_sigs = snapshot.fiber_start_sigs;
        self.ref_bound_locals = snapshot.ref_bound_locals;
        self.tagged_ref_locals = snapshot.tagged_ref_locals;
        self.ref_alias_groups = snapshot.ref_alias_groups;
        self.reference_marker_array_locals = snapshot.reference_marker_array_locals;
        self.borrowed_element_ref_locals = snapshot.borrowed_element_ref_locals;
        self.ref_cell_owner_locals = snapshot.ref_cell_owner_locals;
        self.ref_cell_bindings = snapshot.ref_cell_bindings;
        self.ref_cell_governing = snapshot.ref_cell_governing;
        self.foreach_int_key_locals = snapshot.foreach_int_key_locals;
        self.array_conversions = snapshot.array_conversions;
        self.speculating = snapshot.speculating;
        self.closures.truncate(snapshot.closure_count);
        self.pending_static_callable_result = snapshot.pending_static_callable_result;
        self.closure_counter = snapshot.closure_counter;
        self.hidden_temp_counter = snapshot.hidden_temp_counter;
        self.expression_depth = snapshot.expression_depth;
        self.reference_call_context = snapshot.reference_call_context;
        crate::ir_lower::diagnostics::rollback_to(snapshot.refusals);
        self.pointer_reference_bindings.truncate(snapshot.pointer_reference_bindings);
        self.typed_reference_bindings.truncate(snapshot.typed_reference_bindings);
        self.scoped_write_scopes = snapshot.scoped_write_scopes;
        self.taken_owned_temp_values = snapshot.taken_owned_temp_values;
        self.call_argument_evaluation_scopes = snapshot.call_argument_evaluation_scopes;
        self.deferred_object_param_checks = snapshot.deferred_object_param_checks;
        self.borrowed_string_call_operands = snapshot.borrowed_string_call_operands;
        self.live_native_mutation_locals = snapshot.live_native_mutation_locals;
        self.string_offset_receivers = snapshot.string_offset_receivers;
        self.borrowed_string_calls_enabled = snapshot.borrowed_string_calls_enabled;
        self.owned_string_cast_locals = snapshot.owned_string_cast_locals;
        self.provisional_borrowed_string_casts = snapshot.provisional_borrowed_string_casts;
        self.append_update_cell_aliases = snapshot.append_update_cell_aliases;
        self.property_ref_alias_sources = snapshot.property_ref_alias_sources;
        self.argument_guards = snapshot.argument_guards;
        self.argument_guard_scopes = snapshot.argument_guard_scopes;
        self.eval_barrier_active = snapshot.eval_barrier_active;
        self.quiet_undefined_reads = snapshot.quiet_undefined_reads;
        self.eval_executed = snapshot.eval_executed;
        self.consuming_string_append_enabled = snapshot.consuming_string_append_enabled;
        self.eval_scope_read_param = snapshot.eval_scope_read_param;
        self.eval_scope_read_names = snapshot.eval_scope_read_names;
        self.eval_scope_write_names = snapshot.eval_scope_write_names;
        self.eval_scope_flush_names = snapshot.eval_scope_flush_names;
        self.numeric_closure_sites = snapshot.numeric_closure_sites;
        self.numeric_tracked_locals = snapshot.numeric_tracked_locals;
        self.final_mixed_locals = snapshot.final_mixed_locals;
        self.integer_local_declarations = snapshot.integer_local_declarations;
        self.conditional_local_declarations = snapshot.conditional_local_declarations;
        self.numeric_proof_sealed = snapshot.numeric_proof_sealed;
    }

    /// Returns the canonical PHP source path associated with this lowered body, if known.
    pub(crate) fn source_path(&self) -> Option<&str> {
        self.source_path.as_deref()
    }


    /// Records PHP's `{closure:<context>:<line>}` label for the closure about to be lowered.
    ///
    /// The context is the file for top-level code, `name()` inside a function, `Class::name()`
    /// inside a method and the enclosing closure's own label inside a closure, the spelling PHP
    /// 8.4+ prints in traces and `__FUNCTION__`.
    pub(crate) fn register_closure_display_name(&mut self, closure_name: &str, line: u32) {
        let enclosing_closure = self
            .builder
            .function()
            .flags
            .is_closure
            .then(|| self.builder.function().display_name.clone())
            .flatten();
        let context = if let Some(enclosing) = enclosing_closure {
            enclosing
        } else if self.in_main {
            self.source_path.clone().unwrap_or_else(|| "unknown".to_string())
        } else {
            format!("{}()", self.php_owner_name())
        };
        self.closure_display_names
            .insert(closure_name.to_string(), format!("{{closure:{context}:{line}}}"));
    }

    /// Returns the label recorded by [`Self::register_closure_display_name`], leaving it in place.
    pub(crate) fn peek_closure_display_name(&self, closure_name: &str) -> Option<String> {
        self.closure_display_names.get(closure_name).cloned()
    }

    /// Takes the label recorded by [`Self::register_closure_display_name`] for `closure_name`.
    pub(crate) fn take_closure_display_name(&mut self, closure_name: &str) -> Option<String> {
        self.closure_display_names.remove(closure_name)
    }

    /// Interns a string literal or metadata name in the module data pool.
    pub(crate) fn intern_string(&mut self, value: &str) -> DataId {
        self.data.intern_string(value)
    }

    /// Converts parsed type syntax into PHP metadata using known packed classes.
    pub(crate) fn type_expr_to_php_type_for_value(&self, type_expr: &TypeExpr) -> PhpType {
        match type_expr {
            TypeExpr::Named(name) => {
                let name = name.as_str().trim_start_matches('\\');
                let php_type = named_type_expr_to_php_type(name);
                if matches!(php_type, PhpType::Object(_)) && self.packed_classes.contains_key(name)
                {
                    PhpType::Packed(name.to_string())
                } else {
                    php_type
                }
            }
            TypeExpr::Buffer(inner) => PhpType::Buffer(Box::new(
                crate::types::width_type_from_type_expr(inner)
                    .unwrap_or_else(|| self.type_expr_to_php_type_for_value(inner)),
            )),
            TypeExpr::Array(inner) => PhpType::Array(Box::new(
                self.type_expr_to_php_type_for_value(inner).as_container_element(),
            )),
            TypeExpr::Nullable(inner) => PhpType::Union(vec![
                PhpType::Void,
                self.type_expr_to_php_type_for_value(inner),
            ]),
            TypeExpr::Union(members) => PhpType::Union(
                members
                    .iter()
                    .map(|member| self.type_expr_to_php_type_for_value(member))
                    .collect(),
            ),
            other => type_expr_to_php_type(other),
        }
    }

    /// Interns a global-name metadata string in the module data pool.
    pub(crate) fn intern_global_name(&mut self, value: &str) -> DataId {
        self.data.intern_global_name(value)
    }

    /// Interns a function-name metadata string in the module data pool.
    pub(crate) fn intern_function_name(&mut self, value: &str) -> DataId {
        self.data.intern_function_name(value)
    }

    /// Interns a class-name metadata string in the module data pool.
    pub(crate) fn intern_class_name(&mut self, value: &str) -> DataId {
        self.data.intern_class_name(value)
    }

    /// Returns the flow-sensitive type fact recorded for a local, if lowering has one.
    pub(crate) fn local_type_fact(&self, name: &str) -> Option<&PhpType> {
        self.local_types.get(name)
    }

    /// Returns the current known PHP type for a local or `Mixed` when unknown.
    pub(crate) fn local_type(&self, name: &str) -> PhpType {
        self.local_types
            .get(name)
            .cloned()
            .unwrap_or(PhpType::Mixed)
    }

    /// Records a foreach loop-key local whose source is a concretely-indexed
    /// array, so its runtime key is always an integer (see `foreach_int_key_locals`).
    pub(crate) fn mark_foreach_int_key(&mut self, name: &str) {
        self.foreach_int_key_locals.insert(name.to_string());
    }

    /// Returns true when `name` is a foreach loop key known to hold an integer at
    /// runtime despite its Mixed EIR type, so an indexed write can safely coerce it
    /// to int instead of promoting the destination to a hash.
    pub(crate) fn is_foreach_int_key(&self, name: &str) -> bool {
        self.foreach_int_key_locals.contains(name)
    }

    /// Runs `f` with container-write value operands treated as BORROWED.
    ///
    /// The `??=` result temporary is written into the container AND handed to the expression's
    /// consumer. The write therefore only borrows it: `array_set` takes its own reference by
    /// retaining, and the slot keeps hers. Treating it as an owning temporary made the write
    /// consume the slot's reference, and the consumer's release then took the cell to zero
    /// while the container still pointed at it.
    pub(crate) fn with_borrowed_write_operand<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let previous = self.write_operand_is_borrowed;
        self.write_operand_is_borrowed = true;
        let result = f(self);
        self.write_operand_is_borrowed = previous;
        result
    }

    /// Classifies a receiver lease independently of the borrowed RHS of a container write.
    pub(crate) fn with_independent_write_receiver<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let previous = self.write_operand_is_borrowed;
        self.write_operand_is_borrowed = false;
        let result = f(self);
        self.write_operand_is_borrowed = previous;
        result
    }

    /// Makes a borrowed write operand explicit so backend consumers cannot adopt its temp slot.
    pub(crate) fn borrow_write_operand_if_needed(&mut self, value: LoweredValue, span: Span) -> LoweredValue {
        let ty = self.builder.value_php_type(value.value);
        if !self.write_operand_is_borrowed || !Ownership::php_type_needs_lifetime_tracking(&ty) {
            return value;
        }
        let borrowed = self.emit_value(Op::Borrow, vec![value.value], None, ty,
            Op::Borrow.default_effects(), Some(span));
        self.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        borrowed
    }

    /// Returns the storage type for a `global` alias name.
    ///
    /// Under `--web`, request superglobals resolve to their fixed
    /// `AssocArray{Str, Mixed}` type directly: inside a function the
    /// `top_level_env` snapshot may not carry them, but their global slot
    /// must still be a Hash pointer (not a boxed Mixed cell) so the function
    /// read agrees with the prelude's StoreGlobal. Outside `--web` nothing
    /// pre-initializes that shared global storage, so trusting the fixed Hash
    /// type here would read a null/zeroed `.comm` slot as a live Hash pointer
    /// and crash; fall through to the ordinary env lookup (typically `Mixed`)
    /// instead. Ordinary PHP globals use boxed Mixed storage in every scope
    /// because a function declaring `global $x` may replace its runtime type.
    pub(crate) fn global_alias_type(&self, name: &str) -> PhpType {
        if self.web && crate::superglobals::is_superglobal(name) {
            return crate::superglobals::superglobal_type();
        }
        PhpType::Mixed
    }

    /// Returns the prescanned value and PHP type for a global constant name.
    pub(crate) fn constant_value(&self, name: &str) -> Option<(ExprKind, PhpType)> {
        self.constants
            .get(name)
            .or_else(|| self.constants.get(elephc_builtin_contract::canonical_constant_name(name)))
            .cloned()
    }

    /// Returns a class or interface constant expression resolved with PHP lookup order.
    ///
    /// A constant whose initializer leads back to itself answers the `Error` PHP throws when it
    /// is read, so no caller follows the cycle.
    pub(crate) fn scoped_constant_value(
        &self,
        class_name: &str,
        const_name: &str,
    ) -> Option<crate::parser::ast::Expr> {
        let scopes = crate::types::checker::constant_cycles::ConstantScopes {
            classes: self.classes, interfaces: self.interfaces, enums: self.enums,
            finite: &self.finite_constants,
        };
        if let Some((message, span)) = scopes.self_reference(class_name, const_name) {
            return Some(crate::types::checker::deferred_default_error(message, span));
        }
        let mut current = Some(class_name);
        while let Some(name) = current {
            if let Some(info) = self.classes.get(name) {
                if let Some(value) = info.constants.get(const_name) {
                    return self.constant_value_in_scope(value, name);
                }
                current = info.parent.as_deref();
            } else {
                current = None;
            }
        }
        if let Some(info) = self.classes.get(class_name) {
            for interface_name in &info.interfaces {
                if let Some(value) = self.interface_constant_value(interface_name, const_name) {
                    return Some(value);
                }
            }
        }
        self.interface_constant_value(class_name, const_name)
    }

    /// Returns an interface constant expression, including inherited parent interfaces.
    fn interface_constant_value(
        &self,
        interface_name: &str,
        const_name: &str,
    ) -> Option<crate::parser::ast::Expr> {
        let mut visited = HashSet::new();
        let mut queue = vec![interface_name.to_string()];
        while let Some(name) = queue.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if let Some(info) = self.interfaces.get(&name) {
                if let Some(value) = info.constants.get(const_name) {
                    let owner = info.constant_declaring_interfaces.get(const_name)
                        .map(String::as_str).unwrap_or(name.as_str());
                    return self.constant_value_in_scope(value, owner);
                }
                queue.extend(info.parents.iter().cloned());
            }
        }
        None
    }

    /// Returns the class or interface whose declaration `class_name::const_name` resolves to,
    /// searching parent classes first and then implemented and parent interfaces, like
    /// [`Self::scoped_constant_value`].
    pub(crate) fn scoped_constant_owner(&self, class_name: &str, const_name: &str) -> Option<String> {
        let mut current = Some(class_name);
        while let Some(name) = current {
            let Some(info) = self.classes.get(name) else {
                break;
            };
            if info.constants.contains_key(const_name) {
                return Some(name.to_string());
            }
            current = info.parent.as_deref();
        }
        let mut queue = self
            .classes
            .get(class_name)
            .map(|info| info.interfaces.clone())
            .unwrap_or_default();
        queue.push(class_name.to_string());
        let mut visited = HashSet::new();
        while let Some(name) = queue.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if let Some(info) = self.interfaces.get(&name) {
                if info.constants.contains_key(const_name) {
                    let owner = info.constant_declaring_interfaces.get(const_name).unwrap_or(&name);
                    return Some(owner.clone());
                }
                queue.extend(info.parents.iter().cloned());
            }
        }
        None
    }

    /// Binds relative constant receivers before an initializer is lowered in another class.
    fn constant_value_in_scope(&self, value: &crate::parser::ast::Expr, owner: &str) -> Option<crate::parser::ast::Expr> {
        let parent = self.classes.get(owner).and_then(|class| class.parent.as_deref());
        crate::types::checker::normalize_lexical_callable_default(
            &Some(value.clone()), Some(owner), parent,
        ).ok().flatten()
    }

    /// Records a constant discovered while lowering source-order `define()` calls.
    pub(crate) fn register_constant(&mut self, name: String, value: ExprKind, ty: PhpType) {
        self.constants.entry(name).or_insert((value, ty));
    }

    /// Updates the current known PHP type for a local.
    pub(crate) fn set_local_type(&mut self, name: &str, ty: PhpType) {
        self.set_local_type_impl(name, ty, true);
    }

    /// Updates a local type and optionally records a runtime array-layout conversion.
    fn set_local_type_impl(&mut self, name: &str, ty: PhpType, track_array_conversion: bool) {
        let slot = self.local_slots.get(name).copied();
        if let Some(slot) = slot {
            self.builder.widen_local_storage_type(slot, ty.clone());
        }
        // Mirror the slot-storage widening in the era-sequential rebind overrides so a store
        // through a rebound reference compiles against the payload the cell can now hold.
        // Runs before the store's `ref_cell_store_type` query, exactly like the slot widening
        // above. Only existing overrides widen; names without one keep the metadata query.
        if self.is_ref_bound_local(name) || self.ref_cell_owner_slot(name).is_some() {
            if let Some(bound) = self.ref_cell_bindings.get(name).cloned() {
                let widened = crate::ir::widened_local_storage_type_pub(&bound, &ty);
                self.ref_cell_bindings.insert(name.to_string(), widened);
            }
        }
        // Widening a promoted slot re-shapes its cell whole-frame at codegen (the promotion
        // lowering reads the slot's FINAL metadata), so every name bound to that cell —
        // including aliases formed before a rebind that moved the widened name elsewhere —
        // needs an override reflecting the re-shaped cell, or a later store would compile
        // the raw path into the re-shaped (boxed) cell (measured string(0) "" on clean main
        // for a write through an earlier alias after a rebind widened the abandoned cell).
        if let Some(slot) = slot {
            let derived: Vec<String> = self.ref_cell_governing
                .iter()
                .filter(|(_, governing)| **governing == slot)
                .map(|(member, _)| member.clone())
                .collect();
            for member in derived {
                let current = self.ref_cell_bindings.get(&member).cloned()
                    .unwrap_or_else(|| self.ref_cell_store_type(&member, &self.local_type(&member)));
                let widened = crate::ir::widened_local_storage_type_pub(&current, &ty);
                self.ref_cell_bindings.insert(member, widened);
            }
        }
        if track_array_conversion {
            self.record_array_storage_conversion(name, &ty);
        }
        self.local_types.insert(name.to_string(), ty);
    }

    /// Records a runtime layout change independently of the frame slot's storage metadata.
    fn record_array_storage_conversion(&mut self, name: &str, ty: &PhpType) {
        if let Some(target) = array_storage_conversion(self.local_types.get(name), ty) {
            let joined = self.array_conversions.get(name).map_or(target.clone(), |previous| {
                join_array_storage_conversion(previous, &target)
            });
            self.array_conversions.insert(name.to_string(), joined);
        }
    }

    /// Returns the joined array representation conversion observed for a local.
    pub(crate) fn array_conversion(&self, name: &str) -> Option<&PhpType> {
        self.array_conversions.get(name)
    }

    /// Clears conversion facts for the candidate locals before a discovery pass.
    pub(crate) fn forget_array_conversions(&mut self, names: &[String]) {
        for name in names {
            self.array_conversions.remove(name);
        }
    }

    /// Returns whether lowering is currently running only to discover conversions.
    pub(crate) fn is_speculating(&self) -> bool {
        self.speculating
    }

    /// Sets speculative-lowering mode and returns its previous value.
    pub(crate) fn set_speculating(&mut self, speculating: bool) -> bool {
        std::mem::replace(&mut self.speculating, speculating)
    }

    /// Returns whether the next array read lowers without the missing-key warning, and clears
    /// the setting so the reads inside it (its receiver, its key) warn as usual.
    pub(crate) fn take_quiet_array_read(&mut self) -> bool {
        std::mem::take(&mut self.quiet_array_reads)
    }

    /// Sets whether the next array read lowers without the missing-key warning, and returns the
    /// previous setting so the caller can restore it.
    pub(crate) fn set_quiet_array_reads(&mut self, quiet: bool) -> bool {
        std::mem::replace(&mut self.quiet_array_reads, quiet)
    }

    /// Updates only the flow-sensitive PHP type fact for a local.
    pub(crate) fn set_local_logical_type(&mut self, name: &str, ty: PhpType) {
        self.local_types.insert(name.to_string(), ty);
    }

    /// Records a local bound to a pointer by-reference parameter, for the final storage check.
    pub(crate) fn record_pointer_reference_binding(
        &mut self,
        name: &str,
        span: Span,
        param_ty: &PhpType,
    ) {
        if let Some(slot) = self.local_slots.get(name).copied() {
            self.pointer_reference_bindings.push(PointerReferenceBinding {
                slot,
                name: name.to_string(),
                span,
                param_ty: param_ty.clone(),
            });
        }
    }

    /// Refuses each pointer by-reference binding whose local did not end up a pointer word.
    ///
    /// The callee reads and writes a raw pointer word through the reference. A frame slot is a
    /// pointer word when every store into it was `null`, a packed record address or a pointer
    /// (`pointer_word_storage` in `crate::ir::builder`; a `null`-only local bound here is retyped
    /// to the parameter's `?ptr<T>` first). A slot that a reference or `global` aliases, or that
    /// also holds another type, is boxed, so the caller would misread what the callee wrote.
    /// Final storage is known only once the whole body is lowered.
    pub(crate) fn refuse_pointer_reference_bindings(&self) {
        for binding in &self.pointer_reference_bindings {
            let storage = self.builder.local_php_type(binding.slot);
            if matches!(storage.codegen_repr(), PhpType::Pointer(_)) {
                continue;
            }
            let shown = crate::types::pointer_param_display(&binding.param_ty);
            crate::ir_lower::diagnostics::refuse(
                binding.span,
                &format!(
                    "${name} cannot bind to a `{shown}` by-reference parameter: the callee writes \
                     a pointer word back, but ${name} is not stored as one (a reference or a \
                     `global` statement aliases it, or it holds another type somewhere in this \
                     scope). Declare it as `{shown} ${name} = null;`",
                    name = binding.name,
                ),
            );
        }
    }

    /// Returns `true` if a local slot has already been declared for `name`.
    pub(crate) fn has_local_slot(&self, name: &str) -> bool {
        self.local_slots.contains_key(name)
    }

    /// Returns the declared scalar a store of the value at `site` into `$name` binds to, as the
    /// checker decided it (`CheckResult::typed_scalar_store_sites`), or `None`.
    pub(crate) fn declared_scalar_store(&self, name: &str, site: Span) -> Option<PhpType> {
        self.typed_scalar_store_sites.get(&(name.to_string(), site)).cloned()
    }

    /// Declares a local slot if it does not already exist.
    pub(crate) fn declare_local(&mut self, name: &str, php_type: PhpType) -> LocalSlotId {
        self.declare_local_with_kind(name, php_type, LocalKind::PhpLocal)
    }

    /// Counts earlier storage bindings of one PHP name, independently of unrelated hidden slots.
    /// Parameter COW shadows are separate storage epochs and retain their generated suffix.
    pub(crate) fn local_binding_ordinal(&self, name: &str, slot: Option<LocalSlotId>) -> usize {
        let locals = &self.builder.function().locals;
        let limit = slot.map_or(locals.len(), |slot| slot.as_raw() as usize);
        locals.iter().take(limit).filter(|local| local.name.as_deref().is_some_and(|stored| {
            stored == name || stored.strip_suffix("#cow") == Some(name)
        })).count()
    }

    /// Applies a replay constraint only to its original binding, including before the first store.
    pub(crate) fn is_final_mixed_local(&self, name: &str) -> bool {
        self.final_mixed_locals.get(name).is_some_and(|bindings| {
            bindings.contains(&self.local_binding_ordinal(name, self.local_slots.get(name).copied()))
        })
    }

    /// Returns whether the current binding of `name` is a counter with a proven integer seed.
    ///
    /// Resolved like `is_final_mixed_local`, so the answer also holds before the binding's first
    /// store mints its slot.
    pub(crate) fn is_int_seed_binding(&self, name: &str) -> bool {
        self.int_seed_bindings.get(name).is_some_and(|bindings| {
            bindings.contains(&self.local_binding_ordinal(name, self.local_slots.get(name).copied()))
        })
    }

    /// Returns the frame storage type a local must use, boxing the locals PHP's `++`/`--`
    /// can retype.
    ///
    /// Two types qualify, for the same reason. `"9"++` is `int(10)`, so a string target
    /// cannot keep concrete `Str` storage; and `PHP_INT_MAX++` is a float, so an int target
    /// cannot keep a raw `I64` one. Widening the slot lazily at the increment is not enough:
    /// the slot type is a whole-frame property, so every OTHER concretely typed access to it
    /// reads the wrong representation. The string case leaked one heap block per read
    /// (`__rt_mixed_cast_string` detaching an owned copy); the int case silently TRUNCATED —
    /// the promoting `ichecked_add` produced a boxed float and the raw slot kept its low
    /// word, so `for ($i = PHP_INT_MAX - 1; …; $i++)` wrapped to the negative minimum where
    /// php prints the float.
    ///
    /// Boxing from the first store — including the incoming-parameter store — keeps every
    /// access on the ordinary boxed-Mixed path instead, and `checked_int_sink` narrows the
    /// slot back to `I64` wherever no access can observe the float, which is what keeps an
    /// ordinary counter loop as fast as it was.
    fn boxed_incdec_storage_type(&self, name: &str, php_type: PhpType) -> PhpType {
        if self.is_final_mixed_local(name) {
            return PhpType::Mixed;
        }
        if !matches!(php_type.codegen_repr(), PhpType::Str) {
            return php_type;
        }
        let key = (self.loop_storage_scope.clone(), name.to_string());
        if self.string_incdec_locals.contains(&key) {
            return PhpType::Mixed;
        }
        php_type
    }

    /// Declares a local slot with the requested role if it does not already exist.
    pub(crate) fn declare_local_with_kind(
        &mut self,
        name: &str,
        php_type: PhpType,
        kind: LocalKind,
    ) -> LocalSlotId {
        if let Some(slot) = self.local_slots.get(name) {
            return *slot;
        }
        let boxed_php_type = if kind == LocalKind::PhpLocal {
            self.boxed_incdec_storage_type(name, php_type.clone())
        } else {
            php_type.clone()
        };
        // An incoming `string` parameter arrives with a `Str` entry already seeded from the
        // signature environment, so the boxed contract has to REPLACE that fact rather than
        // defer to it; otherwise every read of the parameter stays `Str`-typed against the
        // boxed slot the increment needs.
        let overrides_seeded_type = boxed_php_type != php_type;
        let php_type = boxed_php_type;
        let ir_type = value_ir_type(&php_type);
        let slot = self
            .builder
            .add_local(Some(name.to_string()), ir_type, php_type.clone(), kind);
        self.local_slots.insert(name.to_string(), slot);
        self.local_kinds.insert(name.to_string(), kind);
        if let Some(owner) = self.ref_cell_owner_slot(name) {
            self.builder.set_local_ref_cell_owner(slot, owner);
        }
        if overrides_seeded_type {
            self.local_types.insert(name.to_string(), php_type);
        } else {
            // `or_insert`, so an ABANDONED name keeps the `Void` fact `abandon_local_binding`
            // deliberately left behind (that fact is what makes `isset`/`empty`/`??` on the
            // unbound name answer false instead of reading uninitialized storage) — this call
            // mints the fresh slot without overwriting it. The discipline that makes the stale
            // `Void` harmless belongs to the CALLER: every re-binding path pairs its
            // `declare_local` with a `store_local`, which ends by setting the name's type to the
            // stored one. A future caller that declares an abandoned name WITHOUT storing to it
            // would keep reading it as `Void`.
            self.local_types.entry(name.to_string()).or_insert(php_type);
        }
        slot
    }

    /// Rebinds a by-value container or Mixed parameter to an owning copy-on-write shadow slot.
    ///
    /// Call sites pass container pointers as borrows. Concrete containers are retained so their
    /// first mutation observes refcount two and splits. An exact PHP `array` arrives as a boxed
    /// Mixed cell, so its wrapper is cloned before the shadow is published; mutating that cell can
    /// then replace its payload without rewriting caller storage.
    pub(crate) fn privatize_container_param(
        &mut self,
        name: &str,
        php_type: &PhpType,
        span: Option<Span>,
    ) {
        let borrowed = self.load_local(name, span);
        let value = if php_type.codegen_repr() == PhpType::Mixed {
            self.emit_owned_value(
                Op::MixedClone, vec![borrowed.value], None, PhpType::Mixed,
                Op::MixedClone.default_effects(), span,
            )
        } else if crate::types::is_pointer_element_indexed_array(php_type) {
            // A runtime bridge (callable invoker, eval binding) can pass an array of boxed Mixed
            // cells; the conversion consumes this owned reference and returns raw pointer words.
            let owned = crate::ir_lower::ownership::acquire_if_refcounted(self, borrowed, span);
            self.emit_owned_value(
                Op::ArrayToPointerWords, vec![owned.value], None, php_type.clone(),
                Op::ArrayToPointerWords.default_effects(), span,
            )
        } else {
            borrowed
        };
        let shadow = self.builder.add_local(
            Some(format!("{}#cow", name)),
            value_ir_type(php_type),
            php_type.clone(),
            LocalKind::PhpLocal,
        );
        self.local_slots.insert(name.to_string(), shadow);
        self.local_kinds
            .insert(name.to_string(), LocalKind::PhpLocal);
        self.store_local(name, value, php_type.clone(), span);
    }

    /// Rebinds a raw `array<mixed>` variadic collector to an owning slot of PHP's exact `array`.
    ///
    /// The argument may hold a hash behind its indexed type. Boxing records the layout from the
    /// block's heap kind and retains the payload, so the body reads the collector exactly as it
    /// reads an `array` parameter and its first write splits the caller's storage.
    pub(crate) fn privatize_boxed_collector_param(&mut self, name: &str) {
        let php_type = PhpType::php_array();
        let borrowed = self.load_local(name, None);
        let boxed = self.box_value_as_mixed(borrowed, PhpType::Mixed, None);
        let shadow = self.builder.add_local(
            Some(format!("{}#cow", name)),
            value_ir_type(&php_type),
            php_type.clone(),
            LocalKind::PhpLocal,
        );
        self.local_slots.insert(name.to_string(), shadow);
        self.local_kinds
            .insert(name.to_string(), LocalKind::PhpLocal);
        self.local_types.insert(name.to_string(), php_type.clone());
        self.store_local(name, boxed, php_type, None);
    }

    /// Marks a local slot as initialized by caller or synthetic setup.
    pub(crate) fn mark_local_initialized(&mut self, name: &str) {
        if let Some(slot) = self.local_slots.get(name) {
            self.initialized_slots.insert(*slot);
        }
    }

    /// Captures the definitely-initialized local slots at a control-flow split.
    pub(crate) fn initialized_slots_snapshot(&self) -> HashSet<LocalSlotId> {
        self.initialized_slots.clone()
    }

    /// Returns whether a local slot is definitely initialized at this point.
    pub(crate) fn slot_is_initialized(&self, slot: LocalSlotId) -> bool {
        self.initialized_slots.contains(&slot)
    }

    /// Returns whether `name` is an ordinary frame local that lowering has not met yet.
    ///
    /// Such a local has no slot, type fact, storage class or alias, on any path lowered so far,
    /// so its first store is free to choose the frame representation. Program globals, eval
    /// scope names and extern globals live outside the frame and never qualify.
    pub(crate) fn is_unseen_frame_local(&self, name: &str) -> bool {
        !self.local_slots.contains_key(name)
            && !self.local_types.contains_key(name)
            && !self.local_kinds.contains_key(name)
            && !self.is_ref_bound_local(name)
            && self.extern_global_type(name).is_none()
            && !self.should_load_from_eval_scope(name)
            && !self.should_store_to_eval_scope(name)
            && !self.uses_global_storage(name, LocalKind::PhpLocal)
    }

    /// Returns definitely visible PHP locals in declaration order for scope introspection.
    ///
    /// Compiler-generated frame and parser temporaries are `PhpLocal`s like any other by the
    /// time lowering sees them, so they are excluded by the one shared name predicate rather
    /// than by a `LocalKind` of their own: nothing about their ownership, initialization or
    /// store behaviour differs, only their visibility to PHP.
    ///
    /// The bound `$this` of a method frame is excluded for the separate, PHP-semantic reason
    /// spelled out at the filter below, and only here.
    ///
    /// PHP lists a variable at the position of its FIRST binding: reassigning it at another type,
    /// or unsetting and assigning it again, never moves it. Ending a binding gives the name a
    /// newer slot (a retype, an `unset` kill, a storage-only numeric re-bind), so the order key is
    /// the first slot that ever carried the name rather than the one it holds now.
    pub(crate) fn visible_local_names(&self) -> Vec<String> {
        let mut first_slots: HashMap<&str, u32> = HashMap::new();
        for local in &self.builder.function().locals {
            if let Some(name) = local.name.as_deref() {
                first_slots.entry(name).or_insert(local.id.as_raw());
            }
        }
        let mut locals = self
            .local_slots
            .iter()
            .filter_map(|(name, slot)| {
                if crate::names::is_generated_local_name(name.as_str()) {
                    return None;
                }
                // PHP never lists `$this` in `get_defined_vars()`. It is not a variable of the
                // frame: it is the bound object of the method call, which is why PHP also
                // refuses to assign to it. The slot keeps its name and its `PhpLocal` kind, so
                // eval scope synchronization still publishes `$this` into a fragment, where PHP
                // does make it readable; only this PHP-visible enumeration drops it.
                if name.as_str() == "this" {
                    return None;
                }
                let kind = self
                    .local_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(LocalKind::PhpLocal);
                (kind == LocalKind::PhpLocal
                    && self.initialized_slots.contains(slot)
                    && !matches!(self.local_types.get(name), Some(PhpType::Never)))
                .then(|| {
                    let position = first_slots.get(name.as_str()).copied();
                    (position.unwrap_or(slot.as_raw()), name.clone())
                })
            })
            .collect::<Vec<_>>();
        locals.sort_by_key(|(slot, _)| *slot);
        locals.into_iter().map(|(_, name)| name).collect()
    }

    /// Replaces the definitely-initialized local set after branch lowering or merge analysis.
    pub(crate) fn restore_initialized_slots(&mut self, initialized_slots: HashSet<LocalSlotId>) {
        self.initialized_slots = initialized_slots;
    }

    /// Captures the flow-sensitive local-type facts at a control-flow split.
    pub(crate) fn local_types_snapshot(&self) -> TypeEnv {
        self.local_types.clone()
    }

    /// Restores only the flow-sensitive type facts at a branch split.
    ///
    /// This deliberately avoids `set_local_type`, which would also widen the shared frame slot;
    /// storage widening must survive while each branch gets its own logical type environment.
    pub(crate) fn restore_local_types(&mut self, types: TypeEnv) {
        self.local_types = types;
    }

    /// Returns whether a local is backed by program-global storage.
    pub(crate) fn local_uses_global_storage(&self, name: &str) -> bool {
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        self.uses_global_storage(name, kind)
    }

    /// Returns whether a local is an ordinary frame slot of its own: a PHP local with a slot that
    /// is neither program-global storage nor bound to a reference cell.
    ///
    /// Only such a slot can take the pointer-word storage of a local that holds `null` and
    /// pointers (`pointer_word_storage` in `crate::ir::builder`) by a retype alone: a reference
    /// cell, a global or a static keeps the `null` it already holds in its own representation.
    pub(crate) fn local_is_plain_frame_slot(&self, name: &str) -> bool {
        self.local_kinds.get(name).copied() == Some(LocalKind::PhpLocal)
            && self.local_slots.contains_key(name)
            && !self.local_uses_global_storage(name)
            && !self.is_ref_bound_local(name)
    }

    /// Records that a local currently aliases by-reference storage.
    pub(crate) fn mark_ref_bound_local(&mut self, name: &str) {
        self.ref_bound_locals.insert(name.to_string());
    }

    /// Clears the by-reference alias marker for a local after `unset()`.
    pub(crate) fn unmark_ref_bound_local(&mut self, name: &str) {
        self.ref_bound_locals.remove(name);
        self.borrowed_element_ref_locals.remove(name);
        self.ref_cell_bindings.remove(name);
        self.ref_cell_governing.remove(name);
        self.detach_ref_alias_group(name);
    }

    /// Removes one name from its explicit alias group; the survivors keep sharing one cell.
    pub(crate) fn detach_ref_alias_group(&mut self, name: &str) {
        let Some(root) = self.ref_alias_groups.remove(name) else { return; };
        if root == name {
            let mut survivors: Vec<String> = self.ref_alias_groups
                .iter()
                .filter(|(_, parent)| **parent == name)
                .map(|(member, _)| member.clone())
                .collect();
            // Keep the promoted root deterministic across compilations; every survivor keeps
            // the same cell, so any of them is a valid root.
            survivors.sort();
            if let Some(new_root) = survivors.first().cloned() {
                for member in survivors {
                    self.ref_alias_groups.insert(member, new_root.clone());
                }
            }
        }
    }

    /// Joins two locals into one reference-alias group (`$target =& $source`).
    pub(crate) fn union_ref_aliases(&mut self, target: &str, source: &str) {
        if target == source {
            return;
        }
        // The statement lowerer detaches the target before calling this join, including on Legacy
        // sites. Keeping detachment separate avoids immediately removing a newly formed group.
        let target_root = self
            .ref_alias_groups
            .get(target)
            .cloned()
            .unwrap_or_else(|| target.to_string());
        let source_root = self
            .ref_alias_groups
            .get(source)
            .cloned()
            .unwrap_or_else(|| source.to_string());
        if target_root == source_root {
            return;
        }
        let members: Vec<String> = self.ref_alias_groups
            .iter()
            .filter(|(_, parent)| **parent == source_root)
            .map(|(member, _)| member.clone())
            .collect();
        for member in members {
            self.ref_alias_groups.insert(member, target_root.clone());
        }
        self.ref_alias_groups.insert(source_root, target_root.clone());
        self.ref_alias_groups.insert(target_root.clone(), target_root.clone());
        self.ref_alias_groups.insert(target.to_string(), target_root.clone());
        self.ref_alias_groups.insert(source.to_string(), target_root);
    }

    /// Publishes a store through one reference alias to every local sharing the cell.
    ///
    /// `$r = &$c; $r = 1` changes both names' runtime value. Without this, a later read of `$c`
    /// is still typed with its pre-alias `null` fact, so `echo`/`var_dump` take the null path.
    fn set_ref_alias_group_type(&mut self, name: &str, ty: PhpType) {
        let Some(root) = self.ref_alias_groups.get(name).cloned() else { return; };
        let members: Vec<String> = self.ref_alias_groups
            .iter()
            .filter(|(_, parent)| **parent == root)
            .map(|(member, _)| member.clone())
            .collect();
        for member in members {
            self.local_types.insert(member.clone(), ty.clone());
            // Publish the written type to the era-sequential binding proof of every member
            // sharing the cell. A member whose binding is already boxed (Mixed) keeps it: the
            // boxed payload carries its own runtime tag, and narrowing the proof would compile
            // later raw stores into a canonical cell. Whole-frame slot/owner metadata is
            // deliberately left untouched — retyping it corrupted the earlier eras' lowering
            // that still reads it (Greptile P1 "Rebinding damages earlier alias values",
            // SHA 3d84dc5ef6); the era-sequential table carries the post-write type instead.
            if let Some(bound) = self.ref_cell_bindings.get(&member).cloned() {
                if bound.codegen_repr() != PhpType::Mixed {
                    self.ref_cell_bindings.insert(member.clone(), ty.clone());
                }
            }
        }
    }

    /// Closes every explicit alias group after an `if`/`switch`/`try`/loop.
    ///
    /// Alias membership is not path-merged across branches or loop iterations. Dynamic logical
    /// views and Mixed cells become `Mixed`; concrete cells keep their layout. The group is then
    /// forgotten so a later store cannot publish a path-local type to the others.
    ///
    /// `members_before` names the members present before the construct: a branch may have
    /// detached one of them (`unset`), which removes it from the map but must still widen the
    /// names bound on the other path.
    pub(crate) fn widen_ref_alias_groups_for_control_flow(&mut self, members_before: &[String]) {
        if self.ref_alias_groups.is_empty() && members_before.is_empty() { return; }
        let mut members = members_before.to_vec();
        members.extend(self.ref_alias_groups.keys().cloned());
        members.sort();
        members.dedup();
        for member in members {
            let dynamic_view = matches!(self.local_type(&member).codegen_repr(),
                PhpType::Void | PhpType::Never | PhpType::Mixed | PhpType::Union(_));
            let mixed_cell = self.ref_cell_owner_slot(&member).is_some_and(|owner|
                self.builder.local_php_type(owner).codegen_repr() == PhpType::Mixed);
            if !dynamic_view && !mixed_cell {
                continue;
            }
            self.set_local_logical_type(&member, PhpType::Mixed);
        }
        self.ref_alias_groups.clear();
    }

    /// Returns the locals currently sharing an explicit alias group.
    pub(crate) fn ref_alias_group_members(&self) -> Vec<String> {
        let mut members: Vec<String> = self.ref_alias_groups.keys().cloned().collect();
        members.sort();
        members
    }

    /// Records that an array local can carry invoker reference-marker cells.
    pub(crate) fn mark_reference_marker_array_local(&mut self, name: &str) {
        self.reference_marker_array_locals.insert(name.to_string());
    }

    /// Clears the marker-container fact after the local is replaced or unset.
    pub(crate) fn clear_reference_marker_array_local(&mut self, name: &str) {
        self.reference_marker_array_locals.remove(name);
    }

    /// Returns whether storage-aware writes are required to preserve reference-marker cells.
    pub(crate) fn local_may_contain_reference_markers(&self, name: &str) -> bool {
        self.reference_marker_array_locals.contains(name)
    }

    /// Captures marker-container facts at a control-flow split.
    pub(crate) fn reference_marker_array_locals_snapshot(&self) -> HashSet<String> {
        self.reference_marker_array_locals.clone()
    }

    /// Restores marker-container facts for one control-flow arm.
    pub(crate) fn restore_reference_marker_array_locals(&mut self, markers: HashSet<String>) {
        self.reference_marker_array_locals = markers;
    }

    /// Unions marker-container facts from another reachable control-flow arm.
    pub(crate) fn merge_reference_marker_array_locals(&mut self, markers: &HashSet<String>) {
        self.reference_marker_array_locals.extend(markers.iter().cloned());
    }

    /// Records that a local aliases an interior address borrowed from a live container.
    pub(crate) fn mark_borrowed_element_ref_local(&mut self, name: &str) {
        self.borrowed_element_ref_locals.insert(name.to_string());
    }

    /// Returns true when a local's cell address is borrowed from a container's payload.
    ///
    /// Such an address has no independent cell owner, so no exit path can hand it to a caller:
    /// the container may be released while the caller still holds the alias.
    ///
    /// This is a MAY analysis and deliberately only an early diagnostic. Provenance that no
    /// straight-line marker can settle, such as an alias relayed into a by-reference parameter
    /// from another function, is caught at run time by the owner-zero guard in
    /// `codegen::lower_inst::local_stores::lower_acquire_ref_cell`, which is what makes the
    /// boundary sound on every path.
    pub(crate) fn is_borrowed_element_ref_local(&self, name: &str) -> bool {
        self.borrowed_element_ref_locals.contains(name)
    }

    /// Captures the interior-alias markers so branch arms can be merged instead of overwritten.
    pub(crate) fn borrowed_element_ref_locals_snapshot(&self) -> HashSet<String> {
        self.borrowed_element_ref_locals.clone()
    }

    /// Restores the interior-alias markers captured at a branch split.
    pub(crate) fn restore_borrowed_element_ref_locals(&mut self, markers: HashSet<String>) {
        self.borrowed_element_ref_locals = markers;
    }

    /// Unions another arm's interior-alias markers into the current ones.
    ///
    /// A name bound to an array interior on ONE arm is still an interior alias after the merge,
    /// even when the other arm rebound the same name to a managed cell. Without the union the
    /// arm lowered last would silently decide the marker for both.
    pub(crate) fn merge_borrowed_element_ref_locals(&mut self, markers: &HashSet<String>) {
        for name in markers {
            self.borrowed_element_ref_locals.insert(name.clone());
        }
    }

    /// Returns whether this frame owns the storage that can acquire a managed reference cell.
    ///
    /// Promotion rewrites the local's storage into a heap cell that keeps the variable's
    /// identity, which only works for an ordinary addressable PHP local of this frame.
    /// Globals, static locals, extern globals, eval-scope names and interior aliases keep
    /// storage this frame does not own.
    pub(crate) fn local_can_own_reference_cell(&self, name: &str) -> bool {
        if self.extern_global_type(name).is_some() || self.eval_scope_read_param.is_some() {
            return false;
        }
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        if kind != LocalKind::PhpLocal || self.uses_global_storage(name, kind) {
            return false;
        }
        if self.is_borrowed_element_ref_local(name) {
            return false;
        }
        true
    }

    /// Requires an initialized occupant for conversions that read its previous PHP value.
    pub(crate) fn local_is_promotable_to_ref_cell(&self, name: &str) -> bool {
        self.local_can_own_reference_cell(name)
            && self.local_slots
                .get(name)
                .is_some_and(|slot| self.initialized_slots.contains(slot))
    }

    /// Returns whether type checking approved widening this exact call argument local to Mixed.
    pub(crate) fn boxed_reference_promotion_is_authorized(
        &self,
        name: &str,
        span: Span,
    ) -> bool {
        span.identifies_a_node()
            && self
                .boxed_reference_promotion_sites
                .get(&(self.loop_storage_scope.clone(), span))
                .is_some_and(|names| names.contains(name))
    }

    /// Returns the frame slot whose Mixed cell a `foreach` key binding may rewrite in place.
    ///
    /// Only a plain PHP local stored as one boxed Mixed cell qualifies: the binding is about to
    /// replace that cell, and the frame is its owner. A reference alias, a global or static
    /// backing store, an extern global and an eval-scope name are all written through another
    /// storage path, so their slot must not lend its cell.
    pub(crate) fn reusable_foreach_key_slot(&self, name: &str) -> Option<LocalSlotId> {
        if self.is_ref_bound_local(name)
            || self.local_uses_global_storage(name)
            || self.extern_global_type(name).is_some()
            || self.should_store_to_eval_scope(name)
            || self.append_update_cell_aliases.contains(name)
        {
            return None;
        }
        let slot = *self.local_slots.get(name)?;
        let local = self.builder.function().locals.get(slot.as_raw() as usize)?;
        (local.kind == LocalKind::PhpLocal
            && local.ir_type == IrType::Heap(crate::ir::IrHeapKind::Mixed)
            && local.php_type.codegen_repr() == PhpType::Mixed
            && self.local_type(name).codegen_repr() == PhpType::Mixed)
            .then_some(slot)
    }

    /// Returns true when a local is currently modeled as a by-reference alias.
    pub(crate) fn is_ref_bound_local(&self, name: &str) -> bool {
        self.ref_bound_locals.contains(name)
    }

    /// Returns the hidden internal-array-pointer cursor slot for `variable`, declaring it
    /// on first use.
    ///
    /// PHP keeps the internal pointer on the hashtable itself. elephc's array and hash
    /// headers have no room for it — widening either would shift every offset in every
    /// runtime helper and inline lowering — so the cursor lives in a hidden `Int` frame
    /// slot beside the array local, named after that local so repeated calls on the same
    /// variable share one cursor.
    ///
    /// The slot is seeded with `0` at the END of the entry block, which is where PHP's
    /// freshly-created array starts its pointer. Appending there (rather than at the call
    /// site) is what makes `while (current($a) !== false) { next($a); }` work: a call-site
    /// seed inside a loop body would rewind the cursor on every iteration. The entry block
    /// stores its terminator separately from its instruction list, so appending after it
    /// has been terminated still lands before the branch and dominates every use.
    pub(crate) fn array_pointer_cursor_slot(&mut self, variable: &str) -> LocalSlotId {
        let name = Self::array_pointer_cursor_name(variable);
        if let Some(slot) = self.local_slots.get(&name) {
            return *slot;
        }
        let slot = self.declare_local_with_kind(&name, PhpType::Int, LocalKind::HiddenTemp);
        self.builder.seed_entry_int_local(slot, 0);
        self.initialized_slots.insert(slot);
        slot
    }

    /// Rewinds a local's internal-array-pointer cursor to the first element, if it has one.
    ///
    /// PHP resets the internal pointer whenever the variable is bound to a different array
    /// (`$a = [1,2,3]; next($a); $a = [4,5,6];` leaves `key($a)` at `0`), because the new
    /// value carries its own hashtable. Assignments lowered BEFORE the variable's first
    /// pointer call see no slot yet and skip this, which is harmless: the cursor is still
    /// sitting on its entry-block seed of `0` at that point.
    pub(crate) fn reset_array_pointer_cursor(&mut self, variable: &str) {
        let name = Self::array_pointer_cursor_name(variable);
        let Some(slot) = self.local_slots.get(&name).copied() else {
            return;
        };
        let zero = self.builder.emit_const_i64(0);
        self.builder.emit_store_local(slot, zero);
    }

    /// Builds the reserved frame-slot name holding one local's internal-array-pointer cursor.
    ///
    /// The `__eir_` prefix cannot appear in PHP source, so the cursor can never collide
    /// with a user variable.
    fn array_pointer_cursor_name(variable: &str) -> String {
        format!("__eir_aptr_{}", variable)
    }

    /// Declares a fresh hidden temporary slot and returns its synthetic name.
    pub(crate) fn declare_hidden_temp(&mut self, php_type: PhpType) -> String {
        let name = format!("__eir_tmp{}", self.hidden_temp_counter);
        self.hidden_temp_counter += 1;
        self.declare_local_with_kind(&name, php_type, LocalKind::HiddenTemp);
        name
    }

    /// Declares a fresh synthetic slot that follows ordinary PHP local-variable ownership.
    ///
    /// `declare_hidden_temp` uses `LocalKind::HiddenTemp`, whose store *moves* an already-owned
    /// expression result into the slot without retaining it. A lowering that desugars a PHP
    /// construct into `$tmp = <place>; ...; <place> = $tmp;` needs the opposite contract: the
    /// read may be a borrowed pointer (a static-property load carries no reference of its own),
    /// so the store must retain and function-exit cleanup must release. Declaring the slot as
    /// `LocalKind::PhpLocal` gives it exactly the ownership rules the equivalent user-written
    /// assignment would have. The `__eir_` prefix cannot appear in PHP source, so the name can
    /// never collide with a user variable.
    ///
    /// The name additionally carries `crate::names::GENERATED_LOCAL_MARKER`. The prefix alone is
    /// a convention the compiler trusts, not a rule PHP enforces, and this temporary is a
    /// `PhpLocal` precisely so its ownership matches a user assignment: without the marker it
    /// was enumerated as a PHP variable and `get_defined_vars()` reported `$__eir_place0` from
    /// any function that sorted a property. Only the name changes; the kind and every store,
    /// retain and release stay exactly as they were.
    pub(crate) fn declare_synthetic_php_local(&mut self, php_type: PhpType) -> String {
        let name = self.next_synthetic_place_local_name();
        self.declare_local_with_kind(&name, php_type, LocalKind::PhpLocal);
        name
    }

    /// Mints the next synthetic place temporary name from the shared frame counter.
    ///
    /// The single spelling site for both place temporaries, so the marker cannot be applied to
    /// one and forgotten on the other.
    pub(crate) fn next_synthetic_place_local_name(&mut self) -> String {
        let name = crate::names::synthetic_place_local_name(self.hidden_temp_counter);
        self.hidden_temp_counter += 1;
        name
    }

    /// Declares a one-shot hidden expression-result temporary.
    pub(crate) fn declare_owned_hidden_temp(&mut self, php_type: PhpType) -> String {
        let name = format!("__eir_tmp{}", self.hidden_temp_counter);
        self.hidden_temp_counter += 1;
        self.declare_local_with_kind(&name, php_type, LocalKind::OwnedTemp);
        name
    }

    /// Returns true when `IterStart` may call `IteratorAggregate::getIterator` on this source.
    ///
    /// An array source is excluded on purpose. The backend still routes a Mixed/Union-element
    /// array through its dynamic dispatch because runtime hash promotion can change the
    /// storage kind, but an array is never heap kind 4, so the aggregate case is unreachable
    /// there. The backend treats the resulting optional owner as authoritative because the
    /// operand's stored PHP type may be widened after this lowering decision.
    pub(crate) fn iter_start_needs_get_iterator_owner(&self, source_ty: &PhpType) -> bool {
        match source_ty.codegen_repr() {
            PhpType::Mixed | PhpType::Union(_) | PhpType::Iterable => true,
            PhpType::Object(name) => self.object_may_invoke_get_iterator(&name),
            _ => false,
        }
    }

    /// Publishes a zeroed Mixed owner for `getIterator()` results when the source can produce one.
    pub(crate) fn publish_iter_start_owner(
        &mut self,
        source_ty: &PhpType,
        span: Span,
    ) -> Option<LocalSlotId> {
        if !self.iter_start_needs_get_iterator_owner(source_ty) {
            return None;
        }
        let name = self.declare_owned_hidden_temp(PhpType::Mixed);
        let slot = self.local_slots[&name];
        self.emit_void(
            Op::PushCallOperandOwner,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::PushCallOperandOwner.default_effects(),
            Some(span),
        );
        Some(slot)
    }

    /// Emits `iter_start` for a source that never republishes a relocated container.
    pub(crate) fn emit_iter_start(
        &mut self,
        source: LoweredValue,
        by_ref: bool,
        span: Span,
    ) -> (LoweredValue, Option<LocalSlotId>, LocalSlotId) {
        self.emit_iter_start_with_origin(source, by_ref, None, span)
    }

    /// Emits `iter_start` after publishing its optional `getIterator()` owner.
    ///
    /// `origin` names the local slot a by-reference simple-variable source was promoted into.
    /// Recording it lets `IterNext` reload the live container after the loop body grew it or
    /// split it through copy-on-write, instead of walking the table the start captured.
    pub(crate) fn emit_iter_start_with_origin(
        &mut self,
        source: LoweredValue,
        by_ref: bool,
        origin: Option<LocalSlotId>,
        span: Span,
    ) -> (LoweredValue, Option<LocalSlotId>, LocalSlotId) {
        let source_ty = self.builder.value_php_type(source.value);
        let owner = self.publish_iter_start_owner(&source_ty, span);
        let state = self.declare_iterator_state();
        let origin = if by_ref { origin } else { None };
        let iterator = self.emit_value(
            Op::IterStart,
            vec![source.value],
            Some(Immediate::IterStart(crate::ir::IterStartMetadata::new(
                state, by_ref, owner, origin,
            ))),
            PhpType::Iterable,
            Op::IterStart.default_effects(),
            Some(span),
        );
        (iterator, owner, state)
    }

    /// Declares one addressable stack record for an iterator's cursor and private anchors.
    pub(crate) fn declare_iterator_state(&mut self) -> LocalSlotId {
        let name = format!("__eir_iterator_state_{}", self.hidden_temp_counter);
        self.hidden_temp_counter += 1;
        self.builder.add_local(
            Some(name),
            IrType::Heap(crate::ir::IrHeapKind::Iterable),
            PhpType::Iterable,
            LocalKind::IteratorState,
        )
    }

    /// Unlinks and releases a published `IterStart` `getIterator()` owner.
    pub(crate) fn retire_iter_start_owner(&mut self, slot: LocalSlotId, span: Span) {
        self.emit_void(
            Op::PopCallOperandOwner,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::PopCallOperandOwner.default_effects(),
            Some(span),
        );
        self.emit_void(
            Op::ReleaseLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(),
            Some(span),
        );
    }

    /// Returns true when a named object or interface type can invoke `getIterator()`.
    ///
    /// Direct `Iterator` implementations (including `Generator`) take precedence and
    /// never call `getIterator()`, so they do not need an owner slot.
    fn object_may_invoke_get_iterator(&self, type_name: &str) -> bool {
        let name = type_name.trim_start_matches('\\');
        if self.type_is_or_implements_interface(name, "Iterator") {
            return false;
        }
        self.type_is_or_implements_interface(name, "IteratorAggregate")
            || self.type_is_or_implements_interface(name, "Traversable")
    }

    /// Returns true when `type_name` is `interface_name` or implements/extends it.
    pub(crate) fn type_is_or_implements_interface(&self, type_name: &str, interface_name: &str) -> bool {
        let type_key = php_symbol_key(type_name);
        let interface_key = php_symbol_key(interface_name);
        if type_key == interface_key {
            return true;
        }
        if self.interfaces.contains_key(type_name) {
            return self.interface_extends(type_name, interface_name);
        }
        let mut current = Some(type_name);
        while let Some(candidate) = current {
            let Some(info) = self.classes.get(candidate) else {
                return false;
            };
            if info.interfaces.iter().any(|implemented| {
                let implemented = implemented.trim_start_matches('\\');
                php_symbol_key(implemented) == interface_key
                    || self.interface_extends(implemented, interface_name)
            }) {
                return true;
            }
            current = info
                .parent
                .as_deref()
                .map(|parent| parent.trim_start_matches('\\'));
        }
        false
    }

    /// Returns true when `interface_name` is `ancestor_name` or extends it.
    fn interface_extends(&self, interface_name: &str, ancestor_name: &str) -> bool {
        let interface_key = php_symbol_key(interface_name.trim_start_matches('\\'));
        let ancestor_key = php_symbol_key(ancestor_name.trim_start_matches('\\'));
        if interface_key == ancestor_key {
            return true;
        }
        let Some(info) = self.interfaces.get(interface_name.trim_start_matches('\\')) else {
            return false;
        };
        info.parents.iter().any(|parent| {
            let parent = parent.trim_start_matches('\\');
            php_symbol_key(parent) == ancestor_key || self.interface_extends(parent, ancestor_name)
        })
    }

    /// Declares a parser-reserved hidden expression-result temporary.
    pub(crate) fn declare_owned_hidden_temp_with_name(
        &mut self,
        name: &str,
        php_type: PhpType,
    ) -> LocalSlotId {
        self.declare_local_with_kind(name, php_type, LocalKind::OwnedTemp)
    }

    /// Ensures this function has a persistent eval context handle slot.
    pub(crate) fn declare_eval_context_local(&mut self) -> LocalSlotId {
        self.declare_local_with_kind(
            EVAL_CONTEXT_LOCAL_NAME,
            PhpType::Int,
            LocalKind::EvalContext,
        )
    }

    /// Ensures this function has a persistent eval scope handle slot.
    pub(crate) fn declare_eval_scope_local(&mut self) -> LocalSlotId {
        self.declare_local_with_kind(EVAL_SCOPE_LOCAL_NAME, PhpType::Int, LocalKind::EvalScope)
    }

    /// Ensures this function has a persistent eval global-scope handle slot.
    pub(crate) fn declare_eval_global_scope_local(&mut self) -> LocalSlotId {
        self.declare_local_with_kind(
            EVAL_GLOBAL_SCOPE_LOCAL_NAME,
            PhpType::Int,
            LocalKind::EvalGlobalScope,
        )
    }

    /// Applies the static part of the eval barrier to visible PHP local storage.
    pub(crate) fn apply_eval_barrier(&mut self) {
        self.eval_barrier_active = true;
        self.invalidate_static_callable_locals();
        self.declare_eval_context_local();
        self.declare_eval_scope_local();
        self.declare_eval_global_scope_local();
        self.declare_eval_main_superglobals();
        let local_names = self
            .local_slots
            .iter()
            .filter_map(|(name, slot)| {
                let kind = self
                    .local_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(LocalKind::PhpLocal);
                (kind == LocalKind::PhpLocal
                    && !crate::names::is_generated_local_name(name))
                .then_some((name.clone(), *slot))
            })
            .collect::<Vec<_>>();
        for (name, slot) in local_names {
            if self.eval_can_widen_binding(&name)
                && eval_barrier_can_widen(&self.builder.local_php_type(slot))
            {
                self.set_local_type(&name, PhpType::Mixed);
            }
        }
        for (name, ty) in self.local_types.clone() {
            let kind = self
                .local_kinds
                .get(&name)
                .copied()
                .unwrap_or(LocalKind::PhpLocal);
            if kind == LocalKind::PhpLocal
                && !crate::names::is_generated_local_name(&name)
                && self.eval_can_widen_binding(&name)
                && eval_barrier_can_widen(&ty)
            {
                self.local_types.insert(name, PhpType::Mixed);
            }
        }
    }

    /// Entry parameter hints constrain arguments, while property aliases keep their cell ABI.
    fn eval_can_widen_binding(&self, name: &str) -> bool {
        !self.is_ref_bound_local(name) || (!self.by_ref_return && self.builder.function().params.iter()
            .any(|parameter| parameter.by_ref && parameter.name == name))
    }

    /// Silences only the variable at the root of this null-probe chain.
    pub(crate) fn begin_quiet_undefined_reads(&mut self, mut operand: &Expr) {
        let root = loop {
            match &operand.kind {
                ExprKind::Variable(name) => break Some((name.clone(), operand.span)),
                ExprKind::ArrayAccess { array, .. } => operand = array,
                ExprKind::PropertyAccess { object, .. }
                | ExprKind::DynamicPropertyAccess { object, .. }
                | ExprKind::NullsafePropertyAccess { object, .. }
                | ExprKind::NullsafeDynamicPropertyAccess { object, .. } => operand = object,
                _ => break None,
            }
        };
        self.quiet_undefined_reads.push(root);
    }

    /// Closes one PHP null-probe operand.
    pub(crate) fn end_quiet_undefined_reads(&mut self) {
        self.quiet_undefined_reads.pop();
    }

    /// Matches the nominated root read, leaving every other subexpression observable.
    pub(crate) fn suppresses_undefined_reads(&self, name: &str, span: Span) -> bool {
        self.quiet_undefined_reads.iter().flatten()
            .any(|(root, site)| root == name && *site == span)
    }

    /// Enables direct eval-scope reads for selected variable names in an AOT eval body.
    pub(crate) fn enable_eval_scope_access(
        &mut self,
        scope_param: String,
        read_names: HashSet<String>,
        write_names: HashSet<String>,
        flush_names: BTreeSet<String>,
    ) {
        self.eval_scope_read_param = Some(scope_param);
        self.eval_scope_read_names = read_names;
        self.eval_scope_write_names = write_names;
        self.eval_scope_flush_names = flush_names;
    }

    /// Flushes selected local slots back into the eval scope before function exit.
    pub(crate) fn emit_eval_scope_finalizer(&mut self, span: Option<Span>) {
        let Some(scope_param) = self.eval_scope_read_param.clone() else {
            return;
        };
        let names = self
            .eval_scope_flush_names
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        for name in names {
            if !self.local_slots.contains_key(&name) {
                continue;
            }
            let scope = self.load_local(&scope_param, span);
            let value = self.load_local(&name, span);
            let name_data = self.intern_global_name(&name);
            self.emit_void(
                Op::EvalScopeSet,
                vec![scope.value, value.value],
                Some(Immediate::GlobalName(name_data)),
                Op::EvalScopeSet.default_effects(),
                span,
            );
        }
    }

    /// Applies the materialized local scope and widens caller slots written by EIR eval AOT.
    pub(crate) fn apply_eval_scope_barrier(&mut self, write_names: &BTreeSet<String>) {
        self.eval_barrier_active = true;
        for name in write_names {
            self.clear_static_callable_local(name);
            self.clear_reflection_class_local(name);
            self.clear_reflection_function_local(name);
            self.clear_reflection_property_local(name);
            self.clear_reflection_method_local(name);
            self.clear_reflection_arg_array_local(name);
            self.clear_fiber_start_sig(name);
        }
        self.declare_eval_scope_local();
        // Scope-sync codegen paths flush program globals into the local scope,
        // so the global-scope handle slot must exist alongside the scope slot.
        self.declare_eval_global_scope_local();
        let widen_names = write_names
            .iter()
            .filter(|name| {
                self.local_kinds.get(*name).copied() == Some(LocalKind::PhpLocal)
                    && self.eval_can_widen_binding(name)
                    && self
                        .local_slots
                        .get(*name)
                        .is_some_and(|slot| eval_barrier_can_widen(&self.builder.local_php_type(*slot)))
            })
            .cloned()
            .collect::<Vec<_>>();
        for name in widen_names {
            self.set_local_type(&name, PhpType::Mixed);
        }
    }

    /// Ensures top-level eval fragments can see `$argc` and `$argv` by name.
    fn declare_eval_main_superglobals(&mut self) {
        if !self.in_main {
            return;
        }
        self.declare_local(EVAL_ARGC_LOCAL_NAME, PhpType::Int);
        self.mark_local_initialized(EVAL_ARGC_LOCAL_NAME);
        self.declare_local(EVAL_ARGV_LOCAL_NAME, PhpType::Array(Box::new(PhpType::Str)));
        self.mark_local_initialized(EVAL_ARGV_LOCAL_NAME);
    }

    /// Returns true after this function has lowered an `eval()` call.
    pub(crate) const fn has_eval_barrier(&self) -> bool {
        self.eval_barrier_active
    }

    /// Records that an `eval()` call was lowered, even when its fragment
    /// compiled through a barrier-free AOT path.
    pub(crate) fn mark_eval_executed(&mut self) {
        self.eval_executed = true;
    }

    /// Returns true when any `eval()` call was lowered in this function.
    /// Unlike `has_eval_barrier`, this also covers barrier-free AOT evals:
    /// dynamic constant probes must consult the eval registry either way.
    pub(crate) const fn eval_executed(&self) -> bool {
        self.eval_executed
    }

    /// Returns the reusable hidden owner slot for a promoted local, declaring it if needed.
    pub(crate) fn declare_ref_cell_owner(&mut self, variable: &str, php_type: PhpType) -> LocalSlotId {
        if let Some(slot) = self.ref_cell_owner_locals.get(variable).copied() {
            self.builder.widen_local_storage_type(slot, php_type);
            return slot;
        }
        let name = format!("__eir_ref_owner{}_{}", self.hidden_temp_counter, variable);
        self.hidden_temp_counter += 1;
        let slot = self.declare_local_with_kind(&name, php_type, LocalKind::RefCell);
        if let Some(variable) = self.local_slots.get(variable).copied() {
            self.builder.set_local_ref_cell_owner(variable, slot);
        }
        self.ref_cell_owner_locals
            .insert(variable.to_string(), slot);
        slot
    }

    /// Returns the hidden owner slot for a promoted local ref-cell, if any.
    pub(crate) fn ref_cell_owner_slot(&self, variable: &str) -> Option<LocalSlotId> {
        self.ref_cell_owner_locals.get(variable).copied()
    }

    /// Gives an incoming managed reference its own PHP parameter binding until unset or exit.
    /// Borrowed frame addresses acquire no heap owner; the backend authenticates the source.
    pub(crate) fn retain_incoming_ref_cell(&mut self, variable: &str) {
        let ty = self.local_type(variable);
        let source = self.declare_local(variable, ty.clone());
        let owner = self.declare_ref_cell_owner(variable, ty);
        // The incoming cell belongs to the caller: no frame slot here governs its shape.
        self.ref_cell_governing.remove(variable);
        self.emit_void(
            Op::RetainLocalRefCell, Vec::new(),
            Some(Immediate::LocalSlotPair { first: source, second: owner }),
            Op::RetainLocalRefCell.default_effects(), None,
        );
        self.initialized_slots.insert(owner);
    }

    /// Returns the physical payload type a store through `variable`'s ref-cell must publish.
    ///
    /// Recursive closures deliberately expose a narrower logical `Callable` view while their
    /// shared capture cell stores boxed `Mixed`. A hidden promotion owner normally records that
    /// physical payload, except for an adopted reference-return cell whose predeclared owner is
    /// conservatively Mixed while the attached cell remains concrete. Borrowed property and
    /// static-property cells have no owner at all, so their logical fallback is authoritative even
    /// when the alias slot itself widened for conditional ref binding.
    fn ref_cell_store_type(&self, variable: &str, fallback: &PhpType) -> PhpType {
        // The era-sequential binding proof wins over whole-frame metadata: after a rebind the
        // metadata describes the widened union of every era while the name points at one
        // specific cell now.
        if let Some(bound) = self.ref_cell_bindings.get(variable) {
            return bound.clone();
        }
        // A by-reference variadic is not an incoming cell (see
        // `is_raw_reference_variadic`): once promoted, its owner records the payload.
        if let Some(parameter) = self
            .builder
            .function()
            .params
            .iter()
            .find(|parameter| parameter.by_ref && !parameter.variadic && parameter.name == variable)
        {
            return parameter.php_type.clone();
        }
        if let Some(owner) = self.ref_cell_owner_slot(variable) {
            if let Some(slot) = self.local_slots.get(variable).copied() {
                let local_type = self.builder.local_php_type(slot);
                if local_type.codegen_repr() != PhpType::Mixed {
                    return local_type;
                }
            }
            return self.builder.local_php_type(owner);
        }
        fallback.clone()
    }

    /// Finds the ref-cell load behind an operand (through ownership wrappers) and returns
    /// the local name, its slot, the load's own result, and the cell's current payload type.
    /// Era-sequential like `ref_cell_store_type`: after a rebind this is the cell the name
    /// points at NOW, not the whole-frame union of every era.
    fn ref_cell_load_target(&self, value: ValueId) -> Option<(String, LocalSlotId, ValueId, PhpType)> {
        let mut pending = vec![value];
        let mut visited = std::collections::HashSet::new();
        while let Some(current) = pending.pop() {
            if !visited.insert(current) {
                continue;
            }
            let Some(inst) = self.builder.value_defining_instruction(current) else {
                continue;
            };
            match inst.op {
                Op::LoadRefCell | Op::LoadRefCellValue => {
                    let Some(Immediate::LocalSlot(slot)) = &inst.immediate else {
                        return None;
                    };
                    let slot = *slot;
                    let name = self
                        .local_slots
                        .iter()
                        .find(|(_, candidate)| **candidate == slot)
                        .map(|(name, _)| name.clone())?;
                    let fallback = self.builder.local_php_type(slot);
                    let cell_ty = self.ref_cell_store_type(&name, &fallback);
                    return Some((name, slot, current, cell_ty));
                }
                Op::Acquire | Op::Move | Op::Borrow | Op::EnsureOwned | Op::MixedClone => {
                    if let Some(first) = inst.operands.first() {
                        pending.push(*first);
                    }
                }
                _ => return None,
            }
        }
        None
    }

    /// Returns the payload type the cell held when a boxed ref-cell value load snapshot was
    /// taken, as recorded at the load's emission. Consumers that materialize an operand AFTER
    /// later arguments ran (a call argument) must read the snapshot with this type: the
    /// cell's current payload type can describe a write a later named argument made, which
    /// the snapshot predates. Returns None when the operand is not (or does not wrap) a
    /// boxed `Op::LoadRefCellValue` load.
    pub(crate) fn ref_cell_value_load_payload_type(&self, value: ValueId) -> Option<PhpType> {
        let (_, _, load, _) = self.ref_cell_load_target(value)?;
        if self.builder.value_defining_op(load) != Some(Op::LoadRefCellValue) {
            return None;
        }
        self.ref_cell_value_load_payloads.get(&load).cloned()
    }

    /// Returns whether `name` is a by-reference variadic parameter still in its raw slot.
    ///
    /// The variadic arrives as an ordinary array whose elements are the callers' reference
    /// markers, so its slot holds that array, not a reference cell (unlike a scalar `&$x`
    /// parameter, whose incoming cell `retain_incoming_ref_cell` adopts). It is marked
    /// ref-bound so element writes reach the callers, but anything that needs a CELL for the
    /// variable itself, such as a by-reference closure capture, must promote it first.
    pub(crate) fn is_raw_reference_variadic(&self, name: &str) -> bool {
        self.ref_cell_owner_slot(name).is_none()
            && self.builder.function().params.iter()
                .any(|parameter| parameter.by_ref && parameter.variadic && parameter.name == name)
    }

    /// Keeps reference captures attached to the physical cell ABI after a logical eval widening.
    pub(crate) fn local_reference_payload_type(&self, name: &str) -> PhpType {
        self.ref_cell_store_type(name, &self.local_type(name))
    }

    /// PHP-visible name of the body being lowered (`"Class::method"` for methods), as
    /// runtime error messages spell it.
    pub(crate) fn owner_name(&self) -> &str {
        &self.owner_name
    }

    /// PHP's name for `class` in messages: an anonymous class reads `class@anonymous`
    /// (`Parent@anonymous`, `Interface@anonymous` for the first declared interface) rather
    /// than its generated `class@anonymous#N` symbol; any other class keeps its name.
    pub(crate) fn php_class_label(&self, class: &str) -> String {
        let class = class.trim_start_matches('\\');
        if !crate::parser::is_anonymous_class_name(class) {
            return class.to_string();
        }
        let base = self.classes.get(class).and_then(|info| info.parent.clone()
            .or_else(|| info.declared_interfaces.first().cloned()))
            .unwrap_or_else(|| "class".to_string());
        format!("{}@anonymous", base.trim_start_matches('\\'))
    }

    /// The body's name as PHP spells it in messages and closure labels: a function an
    /// included file declares is lowered under a generated variant symbol, reported here by
    /// its PHP name; an anonymous class's method reads `class@anonymous::m`
    /// ([`Self::php_class_label`]) as in PHP's return errors.
    pub(crate) fn php_owner_name(&self) -> String {
        if let Some((class, method)) = self.owner_name.split_once("::") {
            return format!("{}::{method}", self.php_class_label(class));
        }
        crate::ir_lower::expr::variant_public_name(&self.owner_name)
            .unwrap_or_else(|| self.owner_name.clone())
    }

    /// Returns a deterministic EIR function name for the next closure literal in this body.
    pub(crate) fn next_closure_name(&mut self) -> String {
        let name = format!(
            "__eir_closure_{}_{}",
            closure_name_fragment(&self.owner_name),
            self.closure_counter
        );
        self.closure_counter += 1;
        name
    }

    /// Returns true when the body being lowered is the get or set hook accessor for `property`.
    ///
    /// `owner_name` is `"Class::method"` for a method body, so this compares the method part against
    /// the synthetic accessor names. Inside a property's own accessor, `$this->property` must read or
    /// write the raw backing slot rather than re-entering the accessor (which would recurse).
    pub(crate) fn in_own_property_accessor(&self, property: &str) -> bool {
        let Some((_, method)) = self.owner_name.split_once("::") else {
            return false;
        };
        method.eq_ignore_ascii_case(&property_hook_get_method(property))
            || method.eq_ignore_ascii_case(&property_hook_set_method(property))
    }

    /// Appends closure functions discovered while lowering expressions in this body.
    pub(crate) fn extend_closures(&mut self, closures: impl IntoIterator<Item = Function>) {
        self.closures.extend(closures);
    }

    /// Returns a closure function accumulated while lowering this body.
    ///
    /// Static `Closure::bind` specialization clones the function so an explicit PHP scope can
    /// change member visibility without mutating the original closure or weakening property
    /// access for unrelated calls.
    pub(crate) fn closure_function(&self, name: &str) -> Option<&Function> {
        self.closures.iter().find(|closure| closure.name == name)
    }

    /// Returns closure functions accumulated in this body once lowering has finished.
    pub(crate) fn into_closures(self) -> Vec<Function> {
        self.closures
    }

    /// Records that the expression just lowered produced a statically known callable.
    pub(crate) fn set_pending_static_callable_result(&mut self, target: StaticCallableBinding) {
        self.pending_static_callable_result = Some(target);
    }

    /// Takes any statically known callable result recorded by the last direct expression.
    pub(crate) fn take_pending_static_callable_result(&mut self) -> Option<StaticCallableBinding> {
        self.pending_static_callable_result.take()
    }

    /// Clears stale callable-result metadata before lowering a new independent expression.
    pub(crate) fn clear_pending_static_callable_result(&mut self) {
        self.pending_static_callable_result = None;
    }

    /// Emits a load from a PHP local slot.
    pub(crate) fn load_local(&mut self, name: &str, span: Option<Span>) -> LoweredValue {
        self.load_local_view(name, span, false)
    }

    /// Borrows a mutation's live boxed cell after its raw native payload arm was separated.
    pub(crate) fn load_local_for_mutation(&mut self, name: &str, span: Option<Span>) -> LoweredValue {
        let Some(mut view) = self.live_native_mutation_locals.get(name).cloned() else {
            return self.load_local(name, span);
        };
        // Native Mixed-element array payloads can be promoted to hash storage by a writer.
        // A concrete current view carries that shape while the entry ABI remains one pointer.
        if matches!(view.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. }) {
            let current = self.local_type(name);
            if matches!(current.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. }) {
                view = current;
            }
        }
        let previous = self.local_types.insert(name.to_string(), view);
        let value = self.load_local_view(name, span, true);
        if let Some(previous) = previous { self.local_types.insert(name.to_string(), previous); }
        else { self.local_types.remove(name); }
        value
    }

    /// Keeps a selected raw mutation layout independent of later RHS value facts.
    pub(crate) fn local_mutation_type(&self, name: &str) -> PhpType {
        self.live_native_mutation_locals.get(name).cloned().unwrap_or_else(|| self.local_type(name))
    }

    /// Identifies a native parameter whose logical value no longer describes its raw cell ABI.
    pub(crate) fn native_mutation_payload_type(&self, name: &str) -> Option<PhpType> {
        if self.local_type(name).codegen_repr() != PhpType::Mixed || !self.is_ref_bound_local(name) {
            return None;
        }
        self.builder.function().params.iter()
            .find(|parameter| parameter.by_ref && parameter.name == name)
            .map(|parameter| parameter.php_type.clone())
            .filter(|ty| ty.codegen_repr() != PhpType::Mixed)
    }

    /// Selects independent observations or a mutation's already-selected writable value view.
    fn load_local_view(&mut self, name: &str, span: Option<Span>, mutation: bool) -> LoweredValue {
        if let Some(php_type) = self.extern_global_type(name) {
            return self.load_extern_global(name, php_type, span);
        }
        if self.should_load_from_eval_scope(name) {
            return self.load_eval_scope_name(name, span);
        }
        let kind = self.local_kinds.get(name).copied().unwrap_or(LocalKind::PhpLocal);
        let uses_global = self.uses_global_storage(name, kind);
        let mut php_type = self.slot_load_php_type(name, uses_global);
        if !uses_global && php_type == PhpType::Void && !self.local_slots.contains_key(name) {
            // Probing an abandoned binding must not allocate a null slot that later widens
            // a fresh string capture to Mixed. The absent local is already known to be null.
            return self.emit_value(
                Op::ConstNull, Vec::new(), None, PhpType::Void,
                Op::ConstNull.default_effects(), span,
            );
        }
        let slot = self.declare_local(name, php_type.clone());
        let is_ref_bound = self.is_ref_bound_local(name) && !uses_global && kind == LocalKind::PhpLocal;
        if is_ref_bound && php_type.codegen_repr() != PhpType::Mixed
            && (self.ref_alias_groups.contains_key(name) || self.conditional_rebind_locals.contains(name))
        {
            // A publication store can widen the logical view past the cell's physical
            // payload: the shared cell stays boxed while the logical type becomes concrete
            // (array, int, …). Loading through the logical type would read the box pointer
            // as a raw payload (measured segfault in in-place by-ref builtins such as
            // sort($r) after `$r = [3, 1, 2]` through an alias formed on a null cell).
            // The override is restricted to explicit alias-group members whose owner and
            // slot metadata both describe a boxed cell: borrowed property/static cells have
            // no owner and keep their logical fallback authoritative, and adopted
            // reference-return cells can carry a conservatively Mixed owner over a concrete
            // cell, so neither may be forced onto the boxed path.
            if let Some(owner) = self.ref_cell_owner_slot(name) {
                let owner_boxed = self.builder.local_php_type(owner).codegen_repr() == PhpType::Mixed;
                let slot_boxed = self.builder.local_php_type(slot).codegen_repr() == PhpType::Mixed;
                if owner_boxed && slot_boxed {
                    php_type = PhpType::Mixed;
                }
            }
        }
        // The payload type the cell holds NOW is also what a boxed value load snapshots:
        // recorded on the load's result so a consumer that materializes later (a call
        // argument, after later arguments ran) can unbox the snapshot with the type it held
        // instead of re-reading the cell.
        let snapshot_payload = (is_ref_bound && !mutation && php_type.codegen_repr() == PhpType::Mixed)
            .then(|| self.ref_cell_store_type(name, &self.builder.local_php_type(slot)));
        let op = match (is_ref_bound, uses_global, kind) {
            (true, _, _) if snapshot_payload.as_ref().is_some_and(|ty| ty.codegen_repr() != PhpType::Mixed) => Op::LoadRefCellValue,
            (true, _, _) => Op::LoadRefCell,
            (false, true, _) => Op::LoadGlobal,
            (false, false, LocalKind::StaticLocal) => Op::LoadStaticLocal,
            _ => Op::LoadLocal,
        };
        if op == Op::LoadRefCellValue { php_type = PhpType::Mixed; }
        let ir_type = value_ir_type(&php_type);
        // Reference-cell reads borrow their pointee. Append normalization chooses the
        // final boxed representation without changing other reference payload contracts.
        let ownership = if op == Op::LoadRefCellValue {
            Ownership::Owned
        } else if op == Op::LoadRefCell
            && Ownership::php_type_needs_lifetime_tracking(&php_type)
        {
            Ownership::Borrowed
        } else {
            Ownership::for_php_type(&php_type)
        };
        let immediate = if uses_global {
            Some(Immediate::GlobalName(self.intern_global_name(name)))
        } else {
            Some(Immediate::LocalSlot(slot))
        };
        let value = self
            .builder
            .emit_with_effects(
                op,
                Vec::new(),
                immediate,
                ir_type,
                php_type,
                ownership,
                op.default_effects(),
                span,
            )
            .expect("load_local produces a value");
        if op == Op::LoadRefCellValue {
            if let Some(payload) = snapshot_payload {
                self.ref_cell_value_load_payloads.insert(value, payload);
            }
        }
        LoweredValue { value, ir_type }
    }

    /// Loads a local mutation view under a caller-selected logical container type.
    ///
    /// A killed binding (`unset()`/`$a = null`) is typed `Void`, but its slot holds a raw
    /// container word. The auto-vivifier needs that word typed as the container it will reuse;
    /// the caller's logical type is restored afterwards so unrelated reads keep their null fact.
    pub(crate) fn load_local_mutation_as(
        &mut self,
        name: &str,
        ty: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let previous = self.local_types.insert(name.to_string(), ty);
        let value = self.load_local_for_mutation(name, span);
        match previous {
            Some(previous) => {
                self.local_types.insert(name.to_string(), previous);
            }
            None => {
                self.local_types.remove(name);
            }
        }
        value
    }

    /// Loads the physical occupant even when an earlier unset left a logical null fact.
    pub(crate) fn load_local_for_retirement_pin(
        &mut self, name: &str, span: Option<Span>,
    ) -> LoweredValue {
        let logical_type = self.local_types.get(name).cloned();
        if logical_type == Some(PhpType::Void) {
            if let Some(slot) = self.local_slots.get(name).copied() {
                self.local_types.insert(name.to_string(), self.builder.local_php_type(slot));
            }
        }
        let value = self.load_local(name, span);
        if let Some(logical_type) = logical_type {
            self.local_types.insert(name.to_string(), logical_type);
        }
        value
    }

    /// Returns the PHP type `load_local` stamps on a read of `name`, without emitting the read.
    ///
    /// `None` means the read is not a frame, reference-cell or global slot load (an extern
    /// global or an eval-scope name). A lowering that picks its shape from the loaded
    /// representation before it evaluates anything asks here, so its choice is the type of the
    /// load that follows.
    pub(crate) fn local_load_php_type(&self, name: &str) -> Option<PhpType> {
        if self.extern_global_type(name).is_some() || self.should_load_from_eval_scope(name) {
            return None;
        }
        let kind = self.local_kinds.get(name).copied().unwrap_or(LocalKind::PhpLocal);
        Some(self.slot_load_php_type(name, self.uses_global_storage(name, kind)))
    }

    /// Selects the representation of a slot or global load for `load_local` and its probe.
    fn slot_load_php_type(&self, name: &str, uses_global: bool) -> PhpType {
        // Under `--web`, superglobals carry a fixed `AssocArray{Str, Mixed}` type
        // in every scope. Ordinary globals remain boxed Mixed cells.
        if uses_global {
            self.global_alias_type(name)
        } else if self.is_final_mixed_local(name) && !self.is_ref_bound_local(name) {
            // Replay fixed the final representation. Preserve its actual runtime tag
            // instead of truncating a promoted float to the entry integer type.
            PhpType::Mixed
        } else {
            self.local_type(name)
        }
    }

    /// Returns whether a read is served by the active eval scope instead of a frame slot.
    pub(crate) fn reads_from_eval_scope(&self, name: &str) -> bool {
        self.should_load_from_eval_scope(name)
    }

    /// Returns true when a variable read should be sourced from the eval scope handle.
    fn should_load_from_eval_scope(&self, name: &str) -> bool {
        let Some(scope_param) = &self.eval_scope_read_param else {
            return false;
        };
        name != scope_param
            && !self.local_slots.contains_key(name)
            && (self.eval_scope_read_names.contains(name)
                || self.eval_scope_write_names.contains(name))
    }

    /// Emits an `EvalScopeGet` for a selected eval-scope variable read.
    fn load_eval_scope_name(&mut self, name: &str, span: Option<Span>) -> LoweredValue {
        let scope_param = self
            .eval_scope_read_param
            .clone()
            .expect("eval scope read mode has a scope parameter");
        let scope = self.load_local(&scope_param, span);
        let name_data = self.intern_global_name(name);
        let value = self
            .builder
            .emit_with_effects(
                Op::EvalScopeGet,
                vec![scope.value],
                Some(Immediate::GlobalName(name_data)),
                IrType::Heap(crate::ir::IrHeapKind::Mixed),
                PhpType::Mixed,
                Ownership::Borrowed,
                Op::EvalScopeGet.default_effects(),
                span,
            )
            .expect("eval_scope_get produces a Mixed value");
        LoweredValue {
            value,
            ir_type: IrType::Heap(crate::ir::IrHeapKind::Mixed),
        }
    }

    /// Returns true when a variable write should be stored into the eval scope handle.
    fn should_store_to_eval_scope(&self, name: &str) -> bool {
        let Some(scope_param) = &self.eval_scope_read_param else {
            return false;
        };
        name != scope_param && self.eval_scope_write_names.contains(name)
    }

    /// Emits an `EvalScopeSet` for a selected eval-scope variable write.
    fn store_eval_scope_name(
        &mut self,
        name: &str,
        value: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let php_type = self.builder.value_php_type(value.value).codegen_repr();
        let previous_slot = self.local_slots.get(name).copied();
        let previous_kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        let scope_param = self
            .eval_scope_read_param
            .clone()
            .expect("eval scope write mode has a scope parameter");
        let scope = self.load_local(&scope_param, span);
        let name_data = self.intern_global_name(name);
        self.emit_void(
            Op::EvalScopeSet,
            vec![scope.value, value.value],
            Some(Immediate::GlobalName(name_data)),
            Op::EvalScopeSet.default_effects(),
            span,
        );
        let slot = self.declare_local(name, php_type.clone());
        self.builder
            .widen_local_storage_type(slot, php_type.clone());
        // Retain before cleanup because a borrowed result can alias the old slot.
        let stored = crate::ir_lower::ownership::acquire_if_refcounted(self, value, span);
        if local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_some_and(|slot| self.initialized_slots.contains(&slot))
        {
            self.release_stored_local_value(name, slot, span);
        }
        if local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_some_and(|slot| !self.initialized_slots.contains(&slot))
            && !self.loop_stack.is_empty()
        {
            self.release_stored_local_value(name, slot, span);
        }
        self.store_slot_with_op(slot, stored, Op::StoreLocal, span);
        self.set_local_type(name, php_type);
        if self.value_needs_release_after_retaining_store(value) {
            crate::ir_lower::ownership::release_if_owned(self, value, span);
        }
        stored
    }

    /// Emits a load using the local slot's concrete frame-storage type.
    ///
    /// This is for cleanup paths that must release the value already present in
    /// a slot. Normal expression reads should use `load_local`, which preserves
    /// the narrower logical type facts from the checker.
    fn load_local_storage(
        &mut self,
        name: &str,
        slot: LocalSlotId,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let ir_type = value_ir_type(&php_type);
        // This load exists specifically to release the owner held by the slot;
        // mark it explicitly so finalization does not mistake it for a deferred
        // borrowed expression load when the storage stays concrete.
        let ownership = Ownership::Owned;
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        let uses_global = self.uses_global_storage(name, kind);
        let is_ref_bound =
            self.is_ref_bound_local(name) && !uses_global && kind == LocalKind::PhpLocal;
        let op = match (is_ref_bound, uses_global, kind) {
            (true, _, _) => Op::LoadRefCell,
            (false, true, _) => Op::LoadGlobal,
            (false, false, LocalKind::StaticLocal) => Op::LoadStaticLocal,
            _ => Op::LoadLocal,
        };
        let immediate = if uses_global {
            Some(Immediate::GlobalName(self.intern_global_name(name)))
        } else {
            Some(Immediate::LocalSlot(slot))
        };
        let value = self
            .builder
            .emit_with_effects(
                op,
                Vec::new(),
                immediate,
                ir_type,
                php_type,
                ownership,
                op.default_effects(),
                span,
            )
            .expect("storage-typed local load produces a value");
        LoweredValue { value, ir_type }
    }

    /// Releases the value currently stored in a local slot using frame-storage metadata.
    pub(crate) fn release_stored_local_value(
        &mut self,
        name: &str,
        slot: LocalSlotId,
        span: Option<Span>,
    ) {
        let storage_type = self.builder.local_php_type(slot);
        if !Ownership::php_type_needs_lifetime_tracking(&storage_type) {
            return;
        }
        let previous = self.load_local_storage(name, slot, storage_type, span);
        crate::ir_lower::ownership::release_if_owned(self, previous, span);
    }

    /// Releases the previous occupant immediately before a retaining store overwrites it.
    ///
    /// The caller must first retain the incoming value because borrowing operations
    /// can return storage that aliases the previous occupant (for example,
    /// `$value = trim($value)`). When the slot's storage type already needs lifetime
    /// tracking this emits a slot retirement that clears the owner before release.
    /// This prevents exceptional frame cleanup from revisiting storage freed by a
    /// throwing destructor. When it does not, the slot can
    /// STILL be widened to refcounted storage by a store lowered later that reaches
    /// this one through a loop back-edge (e.g. an inner `for` counter re-initialized
    /// by the outer body but widened Int→Mixed by its checked-add update). An eval barrier
    /// can similarly restore a future local before its first syntactic store, whose type
    /// may be widened only by a later store. The storage type visible here is stale in
    /// either case, so a deferred `release_local_slot` is emitted: the backend releases
    /// the occupant using the final widened storage type, and
    /// `prune_untracked_release_local_slot_ops` erases the op when the slot never widens
    /// (issue #534: without this, the previous outer iteration's Mixed box leaked on every
    /// re-initialization).
    ///
    /// The deferred op also covers issue #479, which main fixed by deferring only inside loops
    /// for storage that can still widen: a slot typed `Object("Shape")` widened to `Mixed` by a
    /// later store of a different class (`$s = make(); $s = new Sq();`, or a `catch (\Throwable
    /// $e)` reassigned to a `TypeError`) made the eager, concretely typed load an
    /// `__rt_mixed_unbox` + retain whose release cancelled only that retain and never freed the
    /// BOX. Retiring the slot at its final storage type frees the box and the payload it pins,
    /// in and out of loops alike, which is why no loop or widenability guard is needed here.
    ///
    /// A PHP local's untracked storage is not final outside loops either: an `if` join whose
    /// arms disagree on a scalar representation boxes the local on every merge edge
    /// (`stmt::conditionals::scalar_divergence_join`), widening the slot to `Mixed` AFTER stores
    /// that were lowered against a scalar slot. The backend then boxes those earlier stores too,
    /// so `$v = null; if ($c) { $v = $n; }` overwrote the boxed `null` with a boxed int and leaked
    /// the first cell once per call (issue #771). Every overwrite of an initialized PHP local
    /// therefore gets the deferred op, and the prune erases it wherever the slot stayed scalar.
    /// The op cannot run user code at the point it is emitted: an untracked slot holds a scalar
    /// on every path that reaches here, so at most the box of a scalar is freed — which is also
    /// why `instruction_has_opaque_user_code_boundary` keeps callable facts across it.
    ///
    /// Returns whether a `release_local_slot` was emitted. Its backend retirement stores zero
    /// over a boxed `Mixed` slot before dropping the reference, which is what lets an abandoned
    /// numeric binding skip its separate `zero_local_slot` (see
    /// `release_and_abandon_local_binding`).
    pub(crate) fn release_stored_local_value_before_overwrite(
        &mut self,
        name: &str,
        slot: LocalSlotId,
        span: Option<Span>,
    ) -> bool {
        // A ref-bound slot stores an alias, not the payload owner being replaced.
        // StoreRefCell publishes the replacement through that alias before it retires
        // the previous payload, so generic slot cleanup must never release it first.
        if self.is_ref_bound_local(name) {
            return false;
        }
        // A later store or eval synchronization fixes storage for the entire frame,
        // including scalar values overwritten before that widening point. Defer the
        // decision until finalization, which erases releases for slots that stay scalar.
        self.emit_void(
            Op::ReleaseLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(),
            span,
        );
        true
    }

    /// Emits a store to a PHP local slot, updates type facts, and returns the stored value.
    pub(crate) fn store_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let stored = self.store_local_impl(name, value, php_type, span, true);
        // A conditional-depth rebind participant must own a boxed cell before any branch can
        // rebind it: hoist the promotion to this store so every path agrees on the
        // representation (no-op when the local is unmarked or already owns a cell).
        self.force_boxed_ref_cell(name, span);
        stored
    }

    /// Replaces a call argument's representation without resetting its PHP internal array pointer.
    /// Unlike consuming array conversions, boxing retains the old payload and needs normal cleanup.
    pub(crate) fn store_call_argument_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.store_local_impl(name, value, php_type, span, false)
    }

    /// Re-stores a local's CURRENT value in a new representation without rebinding it.
    ///
    /// Boxing a value into a `Mixed` cell (an `if` arm's value on its merge edge, say) keeps the
    /// variable bound to the same array or hash, so PHP's internal pointer must survive it:
    /// `$a = [1, 2]; next($a); if ($c) { $a = null; } current($a);` still reads `2` on the arm
    /// that kept the array. The store otherwise follows `store_local`'s retaining contract.
    pub(crate) fn store_local_representation(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.store_local_impl(name, value, php_type, span, false)
    }

    /// Stores a new local owner, optionally resetting the cursor for a PHP-visible assignment.
    fn store_local_impl(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
        reset_array_cursor: bool,
    ) -> LoweredValue {
        if self.append_update_cell_aliases.contains(name) {
            return crate::ir_lower::expr::store_append_update_cell(self, name, value, span);
        }
        self.clear_static_callable_local(name);
        self.clear_reflection_class_local(name);
        self.clear_reflection_function_local(name);
        self.clear_reflection_property_local(name);
        self.clear_reflection_method_local(name);
        self.clear_reflection_arg_array_local(name);
        self.clear_fiber_start_sig(name);
        if let Some(extern_type) = self.extern_global_type(name) {
            let release_source_after_store = self.value_is_owning_temporary(value);
            self.store_extern_global_name(name, value, span);
            self.set_local_type(name, extern_type);
            if release_source_after_store {
                crate::ir_lower::ownership::release_if_owned(self, value, span);
            }
            return value;
        }
        if self.should_store_to_eval_scope(name) {
            return self.store_eval_scope_name(name, value, span);
        }
        // Binding the variable to a different array gives it a different hashtable, and
        // PHP's internal pointer belongs to the hashtable: rewind the hidden cursor so
        // `$a = [1,2,3]; next($a); $a = [4,5,6];` leaves `key($a)` at `0` like PHP.
        if reset_array_cursor {
            self.reset_array_pointer_cursor(name);
        }
        let previous_slot = self.local_slots.get(name).copied();
        let previous_type = self.local_type(name);
        // A local bound to a `?int &$v` parameter keeps the caller-side tagged cell for the whole
        // body: the callee wrote a 16-byte `{payload, tag}` pair through its address, and widening
        // the slot to a boxed `Mixed` cell would re-read those words as a pointer. The checker
        // re-binds such a name at a recorded retype site when a statement stores another storage
        // class; anything else (an expression-form store, a loop contract) is refused here rather
        // than silently miscompiled.
        if self.tagged_ref_locals.contains(name)
            && previous_slot
                .map(|slot| self.builder.local_php_type(slot))
                .unwrap_or_else(|| previous_type.clone())
                .codegen_repr()
                == PhpType::TaggedScalar
            && !matches!(
                php_type.codegen_repr(),
                PhpType::TaggedScalar
                    | PhpType::Int
                    | PhpType::Bool
                    | PhpType::Void
                    | PhpType::Never
            )
        {
            crate::ir_lower::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "${name} was bound to a `?int &$v` by-reference parameter — the call may itself \
                     be conditional — and keeps that nullable-integer cell for the rest of the \
                     body; this store would replace its storage. Assign the value to a separate \
                     variable, or perform the assignment before the call"
                ),
            );
        }
        // A declared object view can sit over a boxed reference payload. PHP validates that
        // view on entry but still permits the function body to replace the shared cell with a
        // different type. Only a physically raw object cell must reject incompatible stores.
        let ref_cell_store_type = self
            .is_ref_bound_local(name)
            .then(|| self.ref_cell_store_type(name, &previous_type));
        let value = if ref_cell_store_type
            .as_ref()
            .is_some_and(|store_type| matches!(store_type.codegen_repr(), PhpType::Object(_)))
        {
            crate::ir_lower::object_boundaries::coerce_reference_store(
                self,
                name,
                value,
                ref_cell_store_type
                    .as_ref()
                    .expect("an object ref-cell store has a physical type"),
                span,
            )
        } else {
            value
        };
        let previous_kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        let uses_global = self.uses_global_storage(name, previous_kind);
        let php_type = if uses_global {
            self.global_alias_type(name)
        } else if ref_cell_store_type
            .as_ref()
            .is_some_and(|store_type| matches!(store_type.codegen_repr(), PhpType::Object(_)))
        {
            previous_type.clone()
        } else if previous_kind == LocalKind::PhpLocal {
            // A `string` local PHP's `++`/`--` can retype uses boxed Mixed storage from its
            // FIRST store, so no read of the slot is ever typed `Str` against boxed storage.
            self.boxed_incdec_storage_type(name, php_type)
        } else {
            php_type
        };
        let slot = self.declare_local(name, php_type.clone());
        // Backend frame layout uses the final widened slot type for every load
        // and store, so cleanup loads must be typed after this store's widening.
        // For ref-bound locals, keep the existing slot type to avoid widening
        // Int→Mixed mid-function (which would break earlier loads that expect I64).
        // The codegen narrows Mixed→Int at the store point instead.
        let is_ref_bound = self.is_ref_bound_local(name);
        let widen_type = if is_ref_bound {
            previous_type.clone()
        } else {
            php_type.clone()
        };
        let source = value;
        let source_is_owning_temporary = self.value_is_owning_temporary(value);
        let transfer_catch_source_to_store = matches!(
            self.builder.value_defining_op(value.value),
            Some(Op::CatchBind)
        ) && previous_kind != LocalKind::StaticLocal;
        let release_source_after_store =
            self.value_needs_release_after_retaining_store(value)
                && !matches!(previous_kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp)
                && !transfer_catch_source_to_store;
        let transfer_callable_source_to_store = source_is_owning_temporary
            && matches!(php_type.codegen_repr(), PhpType::Callable);
        let transfer_source_to_store =
            transfer_callable_source_to_store || transfer_catch_source_to_store;
        // A `static` local outlives the frame, so a store into one must take its OWN
        // reference. The backend's `lower_store_static_local` already does that via
        // `emit_incref_if_refcounted`, but `PhpType::is_refcounted()` does NOT list
        // `PhpType::Str` — so that incref is a silent no-op for STRINGS specifically, while
        // `release_source_after_store` below still fires. `static $s = ""; $s = f($x);`
        // therefore stored the callee's buffer and then freed it, leaving the static
        // pointing at freed memory that rendered as whatever the allocator handed out next.
        //
        // Retain here for the string case ONLY. Widening this to every static would
        // DOUBLE-count Mixed/Array/Object statics, which the backend already increfs
        // (`static $n = 0; $n = $n + 1;` widens to Mixed through `ichecked_add` and
        // regressed `test_http_response_path_leaves_no_live_heap_blocks` that way).
        // The paired release of the PREVIOUS occupant is emitted below.
        let static_local_store_needs_string_retain = previous_kind == LocalKind::StaticLocal
            && matches!(
                self.builder.value_php_type(value.value).codegen_repr(),
                PhpType::Str
            );
        let store_retains_value = uses_global
            || previous_kind == LocalKind::PhpLocal
            || static_local_store_needs_string_retain;
        // Retain before cleanup because a borrowed result can alias the old slot.
        let value = if store_retains_value
            && !transfer_source_to_store
            && !self.is_ref_bound_local(name)
        {
            crate::ir_lower::ownership::acquire_if_refcounted(self, value, span)
        } else if store_retains_value && !transfer_source_to_store {
            // For ref-bound locals, acquire only when NOT narrowing Mixed→Int.
            // When the source is Mixed and the ref cell's previous type is Int,
            // the ref cell store narrows via __rt_mixed_cast_int, consuming the
            // Mixed box. The release_if_owned at the end frees the original
            // without a paired incref, which is correct for narrowing.
            let source_is_mixed = matches!(
                self.builder.value_php_type(value.value).codegen_repr(),
                PhpType::Mixed
            );
            let target_is_int = matches!(previous_type.codegen_repr(), PhpType::Int);
            if !(source_is_mixed && target_is_int) {
                crate::ir_lower::ownership::acquire_if_refcounted(self, value, span)
            } else {
                value
            }
        } else {
            value
        };
        // An earlier conditional PHP assignment may have populated this slot even when
        // the merge cannot prove definite initialization. A merely declared one-shot temporary
        // has no previous owner; keep its first store free of artificial destructor effects.
        if !uses_global
            && local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_some_and(|slot| {
                self.initialized_slots.contains(&slot)
                    || (previous_kind == LocalKind::PhpLocal
                        && self.assigned_php_local_slots.contains(&slot))
                    || !self.loop_stack.is_empty()
                    || (previous_kind == LocalKind::PhpLocal && self.eval_barrier_active)
            })
        {
            self.release_stored_local_value_before_overwrite(name, slot, span);
        }
        // A first syntactic store inside a loop body (main or function) can still
        // overwrite a prior runtime iteration's value. The same is true after eval, whose
        // backend inventory can reload a future PHP local before this store exists in EIR.
        // Function cleanup locals (including returned slots) are zero-initialized in the
        // prologue, so paths with no prior runtime occupant safely release a null slot.
        if !uses_global
            && local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_none()
            && (!self.loop_stack.is_empty()
                || (previous_kind == LocalKind::PhpLocal && self.eval_barrier_active))
        {
            self.release_stored_local_value_before_overwrite(name, slot, span);
        }
        // NO release of the previous occupant is emitted here for the string case: the
        // BACKEND already does it. `lower_store_static_local` calls
        // `emit_store_result_to_symbol(.., release_previous = true)`, whose `PhpType::Str`
        // arm loads the symbol's current payload and calls `__rt_heap_free_safe` before
        // overwriting it. Emitting a second release here is a DOUBLE FREE — it survived
        // macOS/aarch64 (where the redundant free was absorbed) and was caught by the
        // heap-debug double-free guard on linux-x86_64.
        //
        // So the two layers split cleanly for a static string store: this layer owns the
        // RETAIN (the backend's `emit_incref_if_refcounted` skips `Str`), the backend owns
        // the RELEASE of what it overwrites.
        //
        // The slot widens only AFTER the releases above were emitted, and the two sides read
        // different types on purpose. Every initialized slot gets deferred cleanup, which
        // finalization erases if storage stays scalar. The release is analysed using
        // the slot's type at emission, which still describes what the slot HOLDS: a `string`
        // local being overwritten with `null` retires a string, not the `Mixed` the widened slot
        // will carry. Widening first made that release look like a possible destructor and
        // erased every global-backed closure fact in the frame. The backend lays the frame out
        // from the final widened type either way.
        self.builder.widen_local_storage_type(slot, widen_type);
        if uses_global {
            self.store_global_name(name, slot, value, span);
            self.set_local_type(name, php_type);
            if release_source_after_store && !transfer_source_to_store {
                crate::ir_lower::ownership::release_if_owned(self, source, span);
            }
            return value;
        }
        let is_ref_bound =
            self.is_ref_bound_local(name) && !uses_global && previous_kind == LocalKind::PhpLocal;
        let op = match (is_ref_bound, previous_kind) {
            (true, _) => Op::StoreRefCell,
            (false, LocalKind::StaticLocal) => Op::StoreStaticLocal,
            _ => Op::StoreLocal,
        };
        // Track whether the ref cell store narrows Mixed→Int and releases the
        // source Mixed box in the codegen, so we skip the release_if_owned below.
        let ref_cell_narrowed_mixed_to_int = is_ref_bound
            && matches!(
                self.builder.value_php_type(value.value).codegen_repr(),
                PhpType::Mixed
            )
            && matches!(previous_type.codegen_repr(), PhpType::Int);
        // A ref-cell store publishes its replacement before retiring the old pointee. That
        // retirement can run user destructors and throw, so an owned source whose ordinary
        // post-store release has not run yet needs an unwind-visible owner of its own. The
        // store's acquired value becomes the new pointee owner; this root owns only the source
        // expression lease that normal control flow retires immediately after publication.
        let ref_store_source_owner = if is_ref_bound
            && release_source_after_store
            && !transfer_source_to_store
            && !ref_cell_narrowed_mixed_to_int
        {
            let (_, owner) = crate::ir_lower::expr::root_owned_call_operand(
                self,
                source,
                span.unwrap_or_else(Span::dummy),
            );
            owner
        } else {
            None
        };
        if is_ref_bound {
            let store_type = ref_cell_store_type
                .expect("a ref-bound local has a physical store type");
            let value = self.box_typed_array_for_mixed_ref_cell(value, &store_type, span);
            self.store_ref_cell_slot(slot, value, store_type.clone(), ref_store_source_owner, span);
            let group_type = if php_type.codegen_repr() == PhpType::Mixed
                && store_type.codegen_repr() != PhpType::Mixed
            {
                store_type
            } else {
                php_type.clone()
            };
            self.set_ref_alias_group_type(name, group_type);
        } else {
            self.store_slot_with_op(slot, value, op, span);
        }
        if !is_ref_bound {
            self.set_local_type(name, php_type);
        } else if !self.by_ref_return && self.builder.function().params.iter().any(|parameter|
            parameter.by_ref && parameter.name == name
                && matches!(parameter.php_type.codegen_repr(), PhpType::Int | PhpType::Bool
                    | PhpType::Float | PhpType::Str | PhpType::TaggedScalar))
        {
            // A parameter hint validated entry. A canonical property source can coerce this
            // assignment differently, so later reads need its current PHP tag and value.
            self.set_local_logical_type(name, PhpType::Mixed);
        }
        if let Some(owner) = ref_store_source_owner {
            crate::ir_lower::expr::retire_owned_call_operand(
                self,
                owner,
                span.unwrap_or_else(Span::dummy),
            );
        }
        if release_source_after_store
            && !transfer_source_to_store
            && !ref_cell_narrowed_mixed_to_int
            && ref_store_source_owner.is_none()
        {
            crate::ir_lower::ownership::release_if_owned(self, source, span);
        }
        value
    }

    /// Boxes a typed-array source to `Array(Mixed)` before it is stored through a reference
    /// cell whose element type is `Mixed`.
    ///
    /// `$ref = [1, 2]` where `$ref` aliases an object's `array` (Mixed-element) property stores
    /// the literal's pointer into the shared cell. Without conversion the cell would hold an
    /// `Array(Int)` payload but every read goes through the property's `Array(Mixed)` view, so
    /// element reads (`implode`, `$prop[0]`) would misinterpret the raw scalar slots. Converting
    /// with `ArrayToMixed` boxes each element so the stored array matches the cell's element
    /// type. Empty / `Never`-element sources are left untouched (no elements to box).
    fn box_typed_array_for_mixed_ref_cell(
        &mut self,
        value: LoweredValue,
        cell_ty: &PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let value_ty = self.builder.value_php_type(value.value);
        if !ref_cell_needs_mixed_array_conversion(cell_ty, &value_ty) {
            return value;
        }
        self.emit_value(
            Op::ArrayToMixed,
            vec![value.value],
            None,
            PhpType::Array(Box::new(PhpType::Mixed)),
            Op::ArrayToMixed.default_effects(),
            span,
        )
    }

    /// Stores a synthetic foreach initializer in the local frame without eval-scope sync.
    ///
    /// Fresh `foreach` key/value locals need a concrete frame slot before the first
    /// iteration, but PHP must not observe that setup when the iterable is empty.
    /// Runtime eval-scope writes therefore use this path for the pre-loop null seed
    /// and keep normal `store_local` for values assigned inside the loop body.
    pub(crate) fn store_foreach_initializer_local_only(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let previous_slot = self.local_slots.get(name).copied();
        let previous_kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        let slot = self.declare_local(name, php_type.clone());
        self.builder
            .widen_local_storage_type(slot, php_type.clone());
        let source = value;
        let release_source_after_store = self.value_needs_release_after_retaining_store(value);
        // Retain before cleanup because a borrowed result can alias the old slot.
        let stored = crate::ir_lower::ownership::acquire_if_refcounted(self, value, span);
        if local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_some_and(|slot| self.initialized_slots.contains(&slot))
        {
            self.release_stored_local_value(name, slot, span);
        }
        if local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_some_and(|slot| !self.initialized_slots.contains(&slot))
            && (!self.loop_stack.is_empty()
                || (previous_kind == LocalKind::PhpLocal && self.eval_barrier_active))
        {
            self.release_stored_local_value_before_overwrite(name, slot, span);
        }
        if local_kind_uses_plain_store_cleanup(previous_kind)
            && previous_slot.is_none()
            && (!self.loop_stack.is_empty()
                || (previous_kind == LocalKind::PhpLocal && self.eval_barrier_active))
        {
            self.release_stored_local_value_before_overwrite(name, slot, span);
        }
        self.store_slot_with_op(slot, stored, Op::StoreLocal, span);
        self.set_local_type(name, php_type);
        if release_source_after_store {
            crate::ir_lower::ownership::release_if_owned(self, source, span);
        }
        stored
    }

    /// Returns the declared PHP type for an extern global visible as a variable.
    fn extern_global_type(&self, name: &str) -> Option<PhpType> {
        self.extern_globals.get(name).cloned()
    }

    /// Emits a read from a C extern global symbol instead of a PHP local slot.
    fn load_extern_global(
        &mut self,
        name: &str,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let data = self.intern_global_name(name);
        let ir_type = value_ir_type(&php_type);
        let ownership = Ownership::for_php_type(&php_type);
        let value = self
            .builder
            .emit_with_effects(
                Op::ExternGlobalLoad,
                Vec::new(),
                Some(Immediate::GlobalName(data)),
                ir_type,
                php_type,
                ownership,
                Op::ExternGlobalLoad.default_effects(),
                span,
            )
            .expect("extern_global_load produces a value");
        LoweredValue { value, ir_type }
    }

    /// Emits a write to a C extern global symbol using the already-lowered source value.
    fn store_extern_global_name(&mut self, name: &str, value: LoweredValue, span: Option<Span>) {
        let data = self.intern_global_name(name);
        self.builder.emit_with_effects(
            Op::ExternGlobalStore,
            vec![value.value],
            Some(Immediate::GlobalName(data)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::ExternGlobalStore.default_effects(),
            span,
        );
    }

    /// Releases the boxed local owner before a consuming mutation executes.
    ///
    /// The source load already owns an unboxed concrete reference. Widening the
    /// destination storage before emitting this cleanup makes the final Mixed frame
    /// representation visible, then dropping the old box transfers its payload owner
    /// to the source SSA value so COW sees only real aliases during the mutation.
    pub(crate) fn prepare_mutated_local_owner(
        &mut self,
        name: &str,
        source: LoweredValue,
        replacement_type: PhpType,
        span: Option<Span>,
    ) {
        self.prepare_mutated_local_owner_impl(name, source, replacement_type, span, true);
    }

    /// Widens the destination for a consuming mutation whose BACKEND retires the boxed owner.
    ///
    /// `Op::ArrayToHash` lowering drops the slot's Mixed box itself
    /// (`FunctionContext::release_mutated_source_local_owner`), because the slot can still widen
    /// after this point and only the backend sees the final storage. Emitting the release here as
    /// well dropped the same box twice whenever the storage was already Mixed at lowering time:
    /// `$a = []; $a["x"] = 1;` in a loop of a program that also calls `eval()` freed the box on
    /// the first write of every iteration after the first, silently on x86_64 (its heap-debug
    /// Mixed release never checks liveness) and as a bad refcount on aarch64. Use this for the
    /// conversions the backend retires for; `prepare_mutated_local_owner` stays for the ones it
    /// does not (`ArrayToMixed`, `HashToMixed`, the ensure-unique runtime calls).
    pub(crate) fn prepare_mutated_local_owner_for_backend_retire(
        &mut self,
        name: &str,
        source: LoweredValue,
        replacement_type: PhpType,
        span: Option<Span>,
    ) {
        self.prepare_mutated_local_owner_impl(name, source, replacement_type, span, false);
    }

    /// Shared body of the two consuming-mutation preludes above.
    ///
    /// Declares (or re-declares) the local at `replacement_type`, widens its frame storage so
    /// the final Mixed representation is visible, and, only when `release_box` is set, clears
    /// and retires the previous Mixed box so the source load becomes the container's sole owner
    /// for the mutation. Program-global names return early: their storage is the `_eir_global_*`
    /// symbol, not a frame slot. A ref-bound local never releases here either; its cell alias
    /// is retired by the `StoreRefCell` that publishes the replacement.
    fn prepare_mutated_local_owner_impl(
        &mut self,
        name: &str,
        source: LoweredValue,
        replacement_type: PhpType,
        span: Option<Span>,
        release_box: bool,
    ) {
        let previous_kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        if self.uses_global_storage(name, previous_kind) {
            return;
        }
        let slot = self.declare_local(name, replacement_type.clone());
        let is_ref_bound =
            self.is_ref_bound_local(name) && previous_kind == LocalKind::PhpLocal;
        let source_type = self.builder.value_php_type(source.value).codegen_repr();
        self.builder
            .widen_local_storage_type(slot, replacement_type);
        let storage_type = self.builder.local_php_type(slot).codegen_repr();
        if release_box
            && !is_ref_bound
            && matches!(storage_type, PhpType::Mixed | PhpType::Union(_))
            && !matches!(source_type, PhpType::Mixed | PhpType::Union(_))
        {
            self.emit_void(
                Op::ReleaseLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                Op::ReleaseLocalSlot.default_effects(),
                span,
            );
        }
    }

    /// Emits a consuming local storeback after a mutation or representation change.
    ///
    /// The mutation result already owns the reference that moves into the destination,
    /// so this deliberately skips assignment acquire/release. When the local's final
    /// frame representation is boxed Mixed but the mutation result is concrete, loading
    /// the old value produced a separate owned unboxed reference; release the previous
    /// Mixed box before replacing it so COW generations do not leak.
    pub(crate) fn store_mutated_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.store_mutated_local_impl(name, value, php_type, span, true, true, false)
    }

    /// Stores a one-word container replacement while changing only the local's logical type.
    ///
    /// Indexed-to-hash promotion keeps the same raw pointer slot. Widening the frame metadata from
    /// `Array` to `AssocArray` would instead choose boxed Mixed storage and invalidate earlier
    /// indexed loads, so this path preserves the established frame representation while making
    /// every subsequent load select associative lowering.
    pub(crate) fn store_retyped_container_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.record_array_storage_conversion(name, &php_type);
        self.store_mutated_local_impl(name, value, php_type, span, true, true, true)
    }

    /// Changes only the flow-sensitive view of a raw one-word container slot.
    pub(crate) fn set_retyped_container_local_type(&mut self, name: &str, php_type: PhpType) {
        self.local_types.insert(name.to_string(), php_type);
    }

    /// Stores a by-reference call's internal array normalization without hoisting it.
    ///
    /// Call lowering deliberately captures the operand's concrete representation before adapting
    /// an `array<mixed>` by-reference argument. Treating that adaptation as a statement-level
    /// conversion makes the fixed-point pass pre-widen the operand and breaks concrete builtin
    /// dispatch such as `sort()` and `array_pop()`.
    pub(crate) fn store_call_normalized_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.store_mutated_local_impl(name, value, php_type, span, true, false, false)
    }

    /// Stores a mutation result whose previous boxed local owner was released beforehand.
    pub(crate) fn store_prepared_mutated_local(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        self.store_mutated_local_impl(name, value, php_type, span, false, true, false)
    }

    /// Implements consuming local storeback with caller-selected cleanup timing.
    fn store_mutated_local_impl(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
        release_previous: bool,
        track_array_conversion: bool,
        preserve_frame_storage: bool,
    ) -> LoweredValue {
        self.clear_static_callable_local(name);
        self.clear_reflection_class_local(name);
        self.clear_reflection_function_local(name);
        self.clear_reflection_property_local(name);
        self.clear_reflection_method_local(name);
        self.clear_reflection_arg_array_local(name);
        self.clear_fiber_start_sig(name);
        let previous_kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        let uses_global = self.uses_global_storage(name, previous_kind);
        let slot = self.declare_local(name, php_type.clone());
        if uses_global {
            self.store_global_name(name, slot, value, span);
            if preserve_frame_storage {
                self.local_types.insert(name.to_string(), php_type);
            } else {
                self.set_local_type_impl(name, php_type, track_array_conversion);
            }
            return value;
        }
        let is_ref_bound = self.is_ref_bound_local(name) && previous_kind == LocalKind::PhpLocal;
        let value_type = self.builder.value_php_type(value.value).codegen_repr();
        if preserve_frame_storage {
            self.local_types.insert(name.to_string(), php_type.clone());
        } else {
            self.set_local_type_impl(name, php_type.clone(), track_array_conversion);
        }
        let storage_type = self.builder.local_php_type(slot).codegen_repr();
        if release_previous
            && !is_ref_bound
            && matches!(storage_type, PhpType::Mixed | PhpType::Union(_))
            && !matches!(value_type, PhpType::Mixed | PhpType::Union(_))
        {
            self.release_stored_local_value(name, slot, span);
        }
        match (is_ref_bound, previous_kind) {
            (true, _) => {
                let store_type = self.ref_cell_store_type(name, &php_type);
                self.store_ref_cell_slot(slot, value, store_type, None, span);
                self.set_ref_alias_group_type(name, php_type);
            }
            (false, LocalKind::StaticLocal) => {
                self.store_slot_with_op(slot, value, Op::StoreStaticLocal, span);
            }
            _ => {
                self.store_slot_with_op(slot, value, Op::StoreLocal, span);
            }
        }
        value
    }

    /// Emits `unset($local)`, breaking by-reference aliases without writing through them.
    ///
    /// At a span the CHECKER recorded in `bind_kill_sites` the binding is also ABANDONED: the
    /// name loses its slot mapping, so the next `declare_local` mints a FRESH slot at whatever
    /// type the checker approved for the re-binding assignment. Only the checker decides
    /// eligibility (`Checker::local_binding_is_killable`); the guard consulted here
    /// (`local_binding_slot_is_abandonable`) is about STORAGE, not eligibility — it refuses the
    /// storage shapes where "the name's slot" is not the value's home at all.
    ///
    /// The old value is released and the slot is left cleared either way. That is load-bearing:
    /// the frame epilogue still emits cleanup for every slot whose storage type is refcounted,
    /// including the abandoned one, so leaving the released pointer in place would be a double
    /// free.
    ///
    /// The two forms clear the slot differently, and only the NON-abandoning one can use the
    /// ordinary null store. There the name still resolves to the slot, so the store's widening to
    /// `Mixed` is what a later `isset`/`??` read needs in order to see PHP null. The abandoning
    /// form must NOT widen — every load already lowered above it would keep its narrower IR type
    /// against boxed storage and leak a detached copy per executed read — so it goes through
    /// `release_and_abandon_local_binding`, which zeroes the slot at its own storage type instead.
    ///
    /// The null-store form's `set_local_type(name, Void)` is not branch-sensitive, and in ONE shape
    /// that shows: `unset()` in EXPRESSION position, which is an elephc extension (PHP rejects
    /// `$b = $c ? unset($a) : 1;` as a parse error). Statement-level conditionals snapshot and
    /// restore `local_types` across their arms, so a plain `if ($c) { unset($a); } echo $a;` is
    /// correct; `lower_ternary` restores only `initialized_slots`, so an `unset` in an UNTAKEN
    /// ternary arm still leaves the name typed `Void` (and its slot widened) below the ternary,
    /// and the read prints nothing. That predates local-binding kills — a non-recorded `unset` here
    /// takes exactly the null-store path it took before they existed — and fixing it means giving
    /// expression-level branch merges the `local_types` treatment statement-level ones have, which
    /// would change every ternary arm that assigns, not just this one.
    pub(crate) fn unset_local(
        &mut self,
        name: &str,
        null: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let abandons_binding = span.is_some_and(|span| {
            span.identifies_a_node()
                && self
                    .bind_kill_sites
                    .get(&span)
                    .is_some_and(|killed| killed.contains(name))
        }) && self.local_binding_slot_is_abandonable(name);
        if !self.is_ref_bound_local(name) {
            if abandons_binding {
                self.release_and_abandon_local_binding(name, span);
                return null;
            }
            let kind = self
                .local_kinds
                .get(name)
                .copied()
                .unwrap_or(LocalKind::PhpLocal);
            let uses_global = self.uses_global_storage(name, kind);
            if uses_global {
                self.detach_global_reference(name, span);
            }
            let value = self.store_local(name, null, PhpType::Void, span);
            // Superglobals have no written marker to clear.
            if uses_global && !crate::superglobals::is_superglobal(name) {
                self.clear_global_written(name, span);
            }
            return value;
        }
        // Reference detachment needs its own checker decision. Ordinary binding kills exclude
        // escaped references, and branch-local mapping changes cannot be applied unconditionally.
        let detaches_reference = span.is_some_and(|span| {
            span.identifies_a_node()
                && self.ref_detach_sites.get(&span).is_some_and(|names| names.contains(name))
        }) && self.local_kinds.get(name) == Some(&LocalKind::PhpLocal)
            && !self.local_uses_global_storage(name)
            && !self.extern_globals.contains_key(name)
            && !self.eval_barrier_active
            && self.eval_scope_read_param.is_none();
        self.clear_static_callable_local(name);
        self.clear_reflection_class_local(name);
        self.clear_reflection_function_local(name);
        self.clear_reflection_property_local(name);
        self.clear_reflection_method_local(name);
        self.clear_reflection_arg_array_local(name);
        self.clear_fiber_start_sig(name);
        let slot = self.declare_local(name, PhpType::Void);
        // A conditional capture may leave the current path owning the unpromoted raw value.
        // Keep that destructor boundary explicit before either reference ownership or state ends.
        self.emit_void(
            Op::ReleaseRawLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ReleaseRawLocalSlot.default_effects(),
            span,
        );
        self.release_ref_cell_owner(name, span);
        self.emit_void(
            Op::UnsetLocal,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::UnsetLocal.default_effects(),
            span,
        );
        self.unmark_ref_bound_local(name);
        self.clear_reference_marker_array_local(name);
        if detaches_reference {
            // UnsetLocal clears promotion state, but its null sentinel is not an inert raw
            // string pointer. Zero the old storage without widening the capture's payload ABI.
            self.emit_void(
                Op::ZeroLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                Op::ZeroLocalSlot.default_effects(),
                span,
            );
            self.reset_array_pointer_cursor(name);
            self.ref_cell_owner_locals.remove(name);
            self.initialized_slots.insert(slot);
            self.abandon_local_binding(name);
            return null;
        }
        if self.eval_barrier_active || self.eval_scope_read_param.is_some() {
            // The runtime state word distinguishes an attached native payload cell from the raw
            // zero left after detachment. Preserve the established frame layout so earlier eval
            // synchronization keeps using the cell's physical ABI; only the flow type becomes
            // null after this unset.
            self.local_types.insert(name.to_string(), PhpType::Void);
        } else {
            self.set_local_type(name, PhpType::Void);
        }
        self.initialized_slots.insert(slot);
        null
    }

    /// Returns whether a checker-recorded `unset` kill may abandon this name's frame slot.
    ///
    /// This is NOT a second eligibility judgement — the checker already made that one, and a
    /// name that reaches here with a recorded span is one it approved. What it refuses is every
    /// storage shape where the name's local slot is not the value's home, so abandoning the
    /// mapping would either strand storage the program still reaches by NAME or make the next
    /// `declare_local` mint a plain frame slot for something that lives elsewhere:
    ///
    /// - a superglobal (`$_SERVER`, …) or, inside `main`, any name some `global` statement
    ///   names: those live in `_eir_global_*` symbols, and the checker seeds superglobals into
    ///   every environment without a binding depth, so it can offer them here;
    /// - a `global`/`static` alias slot, a ref-cell, or any other non-`PhpLocal` role;
    /// - an extern C global, whose store path bypasses the slot entirely;
    /// - a name a promoted ref-cell owner still tracks (`ref_cell_owner_locals`), which would
    ///   be left pointing at the abandoned slot's cell;
    /// - anything in a body that runs `eval`, where the eval scope addresses locals BY NAME.
    fn local_binding_slot_is_abandonable(&self, name: &str) -> bool {
        let Some(kind) = self.local_kinds.get(name).copied() else {
            return false;
        };
        if kind != LocalKind::PhpLocal || !self.local_slots.contains_key(name) {
            return false;
        }
        if self.uses_global_storage(name, kind) || self.extern_globals.contains_key(name) {
            return false;
        }
        if self.ref_cell_owner_locals.contains_key(name) || self.is_ref_bound_local(name) {
            return false;
        }
        if self.eval_barrier_active || self.eval_scope_read_param.is_some() {
            return false;
        }
        true
    }

    /// Drops the name-to-slot binding after `unset` released and nulled the slot.
    ///
    /// The slot itself stays in the frame (it is still cleaned up, and any SSA value already
    /// loaded from it stays valid); only the NAME stops resolving to it, so the next
    /// `declare_local` allocates a fresh slot at the re-binding type instead of widening the
    /// old one. The per-name facts that describe the dead binding's storage go with it: a stale
    /// array-representation conversion or foreach-key fact would otherwise be applied to storage
    /// that no longer exists.
    ///
    /// The TYPE fact is reset to `Void` rather than dropped, which puts the name in exactly the
    /// state a never-assigned name has (the checker seeds those `Void` too). PHP still allows
    /// `isset($a)` / `empty($a)` / `$a ?? …` on an unbound name, and those lower as an ordinary
    /// load: with no type fact at all the load would mint a `Mixed` slot and read uninitialized
    /// storage as a pointer (`unset($a, $b); echo isset($a);` segfaulted, measured).
    /// `load_local` emits `ConstNull` for an absent `Void` binding without creating storage.
    /// The probe therefore answers false, and a later store creates a fresh slot at its own type.
    fn abandon_local_binding(&mut self, name: &str) {
        self.local_slots.remove(name);
        self.local_kinds.remove(name);
        self.tagged_ref_locals.remove(name);
        self.ref_cell_bindings.remove(name);
        self.ref_cell_governing.remove(name);
        self.local_types.insert(name.to_string(), PhpType::Void);
        self.array_conversions.remove(name);
        self.foreach_int_key_locals.remove(name);
    }

    /// Ends a local binding: releases the value the old slot owns, ZEROES the slot at its own
    /// storage type, and drops the name-to-slot mapping.
    ///
    /// The single mechanism behind BOTH ways a binding can end — an `unset` the checker recorded
    /// in `bind_kill_sites`, and an incompatible reassignment it recorded in `retype_sites`.
    ///
    /// The slot's storage type is NEVER touched here, and that is the whole design. A slot's
    /// storage type is a whole-FRAME property, so the obvious implementation — a `store_local` of
    /// null at `PhpType::Void` — widened the slot (`Str` joined with `Void` is `Mixed`), and every
    /// load the body had ALREADY lowered above this point kept its `Str` IR type against what was
    /// now boxed storage. Each such read became an unreleased `__rt_mixed_cast_string` detach: one
    /// leaked copy of the string per EXECUTED read, so
    /// `$a = "x" . $n; for (…200000…) { strlen($a); } $a = 5;` died with
    /// `Fatal error: heap memory exhausted` where PHP prints the sum.
    ///
    /// Nor can the null simply be stored at the slot's OWN type. `null` is materialized as an
    /// `I64`, so it lands in the int result register; a `Str` slot is two words written from the
    /// STRING result register pair instead — `(x1, x2)` on aarch64 against `x0` for the int,
    /// entirely disjoint — and nothing coerces an `Int`/`Void` source into that pair
    /// (`coerce_current_result_for_target_store` only handles a `TaggedScalar` target). That store
    /// wrote two STALE registers over the slot instead of clearing it, leaving a live pointer the
    /// frame epilogue's `__rt_heap_free_safe` then freed — a buffer another local still owned.
    /// Measured: `$q = "a" . $n; $r = $q; $q = 1; return $r . "|" . $q;` returned four NUL bytes,
    /// with allocations and frees still balanced because the freed block was a genuinely live one.
    /// (`$r = $q` does take its own copy — `acquire` on a `Str` lowers to `__rt_str_persist`, which
    /// duplicates every source except a `CONCAT_TEMP_HEAP_KIND` block — so the fault really was the
    /// uncleared slot, not a missing copy.)
    ///
    /// `Op::ZeroLocalSlot` is what closes that gap: it writes literal zeros over the slot's words
    /// at the slot's own storage type, so no register-shape coercion is involved and no widening is
    /// needed to make the clear land. Clearing the slot stays load-bearing — the frame epilogue
    /// still emits cleanup for every slot whose storage type is refcounted, the abandoned one
    /// included — and zero is precisely the state both prologues already leave cleanup-tracked
    /// slots in, so that cleanup walks past it.
    ///
    /// The release ordering and the name-keyed facts are the ones `store_local`'s overwrite path
    /// uses, replicated here because there is no value to store: the previous occupant is released
    /// when the slot is live on this path (definitely initialized, or reachable through a loop
    /// back-edge), and the per-name lowering facts that describe the dead binding are cleared.
    ///
    /// A numeric slot skips the zero where it is redundant (see `abandoned_slot_needs_zeroing`),
    /// whichever way its binding ends. Every numeric proof (checked-integer sinking, bounded
    /// counters, scalar promotion, numeric frame cells) refuses a slot that any other opcode
    /// names, so a needless `zero_local_slot` would keep the old binding boxed for the rest of
    /// the function. That matters most for the storage-only re-bind the checker also records in
    /// `retype_sites`: a compatible `int` / `int|float` / `float` / `mixed` reassignment, so two
    /// loops reusing one counter name keep two slots.
    fn release_and_abandon_local_binding(&mut self, name: &str, span: Option<Span>) {
        let Some(slot) = self.local_slots.get(name).copied() else {
            return;
        };
        self.clear_static_callable_local(name);
        self.clear_reflection_class_local(name);
        self.clear_reflection_function_local(name);
        self.clear_reflection_property_local(name);
        self.clear_reflection_method_local(name);
        self.clear_reflection_arg_array_local(name);
        self.clear_fiber_start_sig(name);
        self.reset_array_pointer_cursor(name);
        let storage = self.builder.local_php_type(slot);
        let function = self.builder.function();
        let has_store_owner = slot.as_raw() as usize >= function.params.len()
            && function.instructions.iter().any(|inst| {
                inst.op == Op::StoreLocal && inst.immediate == Some(Immediate::LocalSlot(slot))
            });
        // The same liveness test `store_local` applies before overwriting a slot: release the
        // occupant when this path definitely wrote it, and also when a loop back-edge can carry a
        // previous iteration's value into a slot straight-line flow has not initialized yet.
        // A conditional arm may also have written the owner. Non-parameter cleanup slots start
        // at zero, so retiring that owner is safe on the path where the arm never ran.
        let released = (self.initialized_slots.contains(&slot) || !self.loop_stack.is_empty() || has_store_owner)
            && self.release_stored_local_value_before_overwrite(name, slot, span);
        // The zero also carries the frame's OWNERSHIP claim on a slot no `store_local` writes
        // (`codegen::local_analysis` counts it as a store, so an incoming parameter's prologue
        // retains what the release drops). Only a released slot an ordinary store already
        // claims may go without it.
        let released_store_owner = released && has_store_owner;
        if abandoned_slot_needs_zeroing(&storage, released_store_owner) {
            self.emit_void(
                Op::ZeroLocalSlot,
                Vec::new(),
                Some(Immediate::LocalSlot(slot)),
                Op::ZeroLocalSlot.default_effects(),
                span,
            );
        }
        self.initialized_slots.insert(slot);
        self.abandon_local_binding(name);
    }

    /// Abandons `name`'s binding at a checker-recorded RETYPE site, so the assignment's own store
    /// mints a FRESH slot at the new type instead of widening the old one.
    ///
    /// Called from `lower_assign` AFTER the right-hand side is lowered and BEFORE the store: the
    /// RHS of `$a = "n=" . $a` — and of every compound assignment, which the parser hands over as
    /// an ordinary `Assign` whose value reads the target — must read the OLD binding. Nothing
    /// else may run in between, because the release emitted here frees whatever the old slot
    /// owns; the RHS value has already been computed and (where it captured the old value, as in
    /// `$a = [$a]`) already holds its own reference to it.
    ///
    /// The eligibility judgement is the checker's alone. The gate consulted here is the same
    /// STORAGE gate the `unset` kill uses (`local_binding_slot_is_abandonable`): where the name's
    /// slot is not the value's home, the assignment falls back to the storage-widening path it
    /// used before retypes were lowered, which is correct, just less precise.
    pub(crate) fn rebind_local_for_retype(&mut self, name: &str, span: Option<Span>) {
        if !self.local_binding_slot_is_abandonable(name) {
            return;
        }
        self.release_and_abandon_local_binding(name, span);
    }

    /// Returns whether the checker recorded a binding RETYPE of `name` at this assignment's span.
    ///
    /// Neither half of the key is redundant. `Span::dummy()` names no node, so a decision filed
    /// under it would answer for every compiler-generated assignment in the program; the checker
    /// refuses to record one, and this is the second half of that contract. Span source identity
    /// separates physical files; the local name additionally separates synthesized nodes and
    /// clones that carry one span within a parsed source.
    pub(crate) fn is_recorded_retype_site(&self, span: Span, name: &str) -> bool {
        span.identifies_a_node()
            && self
                .retype_sites
                .get(&span)
                .is_some_and(|retyped| retyped.contains(name))
    }

    /// Returns whether the checker recorded THIS assignment as a boxed store for `name`.
    ///
    /// General mixed-storage decisions use their span/name map and the ordinary storage gate.
    /// Conditional alias stores use a separate exact `(body scope, span, name)` key: that key is
    /// itself the authorization, including on a repeated lowering walk where the name is already
    /// ref-bound. No scope/name-only fallback can authorize a different assignment at another span.
    pub(crate) fn is_recorded_mixed_storage_site(&self, span: Span, name: &str) -> bool {
        if !span.identifies_a_node() {
            return false;
        }
        let alias_store = self.ref_alias_mixed_storage_store_sites.contains(&(
            self.loop_storage_scope.clone(),
            span,
            name.to_string(),
        ));
        if alias_store {
            return self.local_binding_may_force_mixed_alias_storage(name);
        }
        let ordinary_store = self
            .mixed_storage_store_sites
            .get(&span)
            .is_some_and(|boxed| boxed.contains(name));
        ordinary_store && self.local_binding_may_force_mixed_storage(name)
    }

    /// Returns the checker-selected publication mode for one plain-local reference-alias site.
    /// Sites absent from the pre-scan's decision map, including eval fragments with empty maps,
    /// keep the legacy reference lowering rather than guessing that publication is safe.
    pub(crate) fn ref_alias_group_decision(
        &self,
        span: Span,
        target: &str,
        source: &str,
    ) -> crate::types::RefAliasGroupDecision {
        self.ref_alias_group_decisions
            .decisions
            .get(&(
                self.loop_storage_scope.clone(),
                span,
                target.to_string(),
                source.to_string(),
            ))
            .copied()
            .unwrap_or(crate::types::RefAliasGroupDecision::Legacy)
    }

    /// Returns whether the checker promoted THIS write into `name` to hash storage because its
    /// integer key may skip a slot of the non-empty packed array the local holds.
    ///
    /// Keyed by span AND name like `is_recorded_retype_site`. Acting on the decision twice is
    /// harmless (a second promotion of the same write reuses the hash `ArrayToHash` returns), so a
    /// post-typecheck pass may clone such a write without consulting this map.
    pub(crate) fn is_recorded_sparse_key_write(&self, span: Span, name: &str) -> bool {
        span.identifies_a_node()
            && self
                .sparse_key_write_sites
                .get(&span)
                .is_some_and(|written| written.contains(name))
    }

    /// Returns the locals the checker retyped as an int-keyed hash at this key-sort call.
    ///
    /// `None` means the checker kept the receiver packed, so the sort renumbers its keys. The
    /// names share one cell: the receiver and every alias the checker proved for it.
    pub(crate) fn array_layout_change_members(&self, span: Span) -> Option<Vec<String>> {
        if !span.identifies_a_node() {
            return None;
        }
        let mut names = self.array_layout_change_sites.get(&span)?.iter().cloned().collect::<Vec<_>>();
        names.sort();
        Some(names)
    }

    /// Returns whether the checker kept `name` a typed packed local whose storage may become a
    /// hash at run time, so its element writes and appends must dispatch on the heap kind.
    ///
    /// Program storage (globals, statics, reference cells) is excluded: the decision is per body,
    /// and those slots are reached from elsewhere.
    pub(crate) fn is_promotable_array_local(&self, name: &str) -> bool {
        self.promotable_arrays
            .locals
            .contains(&(self.loop_storage_scope.clone(), name.to_string()))
            && !self.is_ref_bound_local(name)
            && self.local_kinds.get(name).copied().unwrap_or(LocalKind::PhpLocal) == LocalKind::PhpLocal
            && !self.uses_global_storage(name, LocalKind::PhpLocal)
    }

    /// Runs `f` with promotable-local reads kept in their typed storage, for an element receiver.
    pub(crate) fn with_promotable_view_suppressed<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let previous = std::mem::replace(&mut self.promotable_view_suppressed, true);
        let result = f(self);
        self.promotable_view_suppressed = previous;
        result
    }

    /// Returns whether the checker typed this read of `name` as the `array<mixed>` view of a
    /// promotable local, and the read is a whole value rather than an element receiver.
    pub(crate) fn is_promotable_array_value_read(&self, name: &str, span: Span) -> bool {
        !self.promotable_view_suppressed
            && !self.promotable_arrays.raw_sites.contains(&(self.loop_storage_scope.clone(), span))
            && self.promotable_arrays.value_reads.contains(&(
            self.loop_storage_scope.clone(),
            span,
            name.to_string(),
        ))
    }

    /// Returns whether `name`'s storage shape can carry the whole-frame boxed-`Mixed` contract.
    ///
    /// The `Mixed` sibling of `local_binding_slot_is_abandonable`, and it refuses the same shapes
    /// for the same reason: where the name's local slot is not the value's home, the frame-wide
    /// promise "every read of this name is a boxed read" is not this layer's to make. Every one of
    /// these already degrades harmlessly inside `store_local` (a global-backed name has its type
    /// overridden by `global_alias_type`, an extern global bypasses the slot, a ref-bound name
    /// stores through its cell at the cell's type) — stating the refusal here makes it a decision
    /// instead of a coincidence, and stops the pre-declare from minting a plain `PhpLocal` slot for
    /// a name whose value lives elsewhere.
    ///
    /// Two deliberate NON-refusals, both differences from the abandonable set rather than
    /// omissions:
    ///
    /// - a name with NO slot yet is exactly what the pre-declare is for, so "no `local_kinds`
    ///   entry" is a pass here where it is a refusal there;
    /// - a body that CALLS `eval` (`eval_barrier_active`) keeps its marks. The kill/retype must
    ///   stand down there because the eval scope addresses locals BY NAME and abandoning a slot
    ///   moves the name's storage out from under it — but boxed `Mixed` is the representation that
    ///   scope wants in the first place, and a marked local the checker already bound `Mixed` would
    ///   miscompile if its slot stayed concrete (`test_branch_divergent_local_survives_an_eval_body`).
    ///
    /// The `eval_scope_read_param` test refuses the SCOPE-AWARE eval-AOT fragment specifically —
    /// it is the only fragment shape that carries a scope param, so it is the only one this test
    /// names. That is not a gap, because no fragment of either shape can reach here in the first
    /// place: both eval-AOT lowerers receive empty decision maps by construction
    /// (`ir_lower::function::eval_aot_decision_maps`), which is where fragments are actually
    /// excluded. What this line adds is a second statement of the same rule on the one shape whose
    /// context is visible from here — a fragment's spans are its own, so a key of the outer
    /// program's that matched one would be an accident.
    fn local_binding_may_force_mixed_storage(&self, name: &str) -> bool {
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        if kind != LocalKind::PhpLocal {
            return false;
        }
        if self.uses_global_storage(name, kind) || self.extern_globals.contains_key(name) {
            return false;
        }
        if self.ref_cell_owner_locals.contains_key(name) || self.is_ref_bound_local(name) {
            return false;
        }
        if self.eval_scope_read_param.is_some() {
            return false;
        }
        true
    }

    /// Storage-shape gate for an exact checker-authorized conditional alias store. Unlike the
    /// ordinary gate, an existing ref-cell owner is expected on a repeated lowering walk; global,
    /// static, extern and eval-scope storage remain refused.
    fn local_binding_may_force_mixed_alias_storage(&self, name: &str) -> bool {
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        kind == LocalKind::PhpLocal
            && !self.uses_global_storage(name, kind)
            && !self.extern_globals.contains_key(name)
            && self.eval_scope_read_param.is_none()
    }

    /// Releases an owned hidden temp's value and clears the slot, so the frame's own cleanup
    /// finds nothing left to release.
    pub(crate) fn release_owned_hidden_temp(&mut self, name: &str, span: Option<Span>) {
        let Some(slot) = self.local_slots.get(name).copied() else {
            return;
        };
        if self.builder.local_kind(slot) != LocalKind::OwnedTemp {
            return;
        }
        self.emit_void(
            Op::ReleaseLocalSlot,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(),
            span,
        );
        self.clear_owned_hidden_temp(name, span);
    }

    /// Clears an owned hidden temp after its value has been loaded into SSA.
    pub(crate) fn clear_owned_hidden_temp(&mut self, name: &str, span: Option<Span>) {
        let Some(slot) = self.local_slots.get(name).copied() else {
            return;
        };
        if self.builder.local_kind(slot) != LocalKind::OwnedTemp {
            return;
        }
        self.emit_void(
            Op::UnsetLocal,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            Op::UnsetLocal.default_effects(),
            span,
        );
    }

    /// Marks only a one-shot owned load whose backing slot has just been cleared.
    pub(crate) fn mark_taken_owned_temp(&mut self, value: ValueId) {
        if self.value_is_owned_temp_load(value) {
            self.taken_owned_temp_values.insert(value);
        }
    }

    /// Distinguishes a transferred merge result from ordinary and still-live local loads.
    pub(crate) fn value_is_taken_owned_temp(&self, value: ValueId) -> bool {
        self.taken_owned_temp_values.contains(&value)
            && self.builder.value_ownership(value) != Ownership::Borrowed
    }

    /// Forces `name` onto a boxed Mixed ref-cell when it participates in a conditional-depth
    /// rebind. Its cell identity would otherwise be created on one path only while slot
    /// metadata is whole-frame: the first store or load after the merge would compile one
    /// representation against the other path's cell (measured segfault — a boxed store
    /// prologue dereferencing a raw int cell's payload word as a pointer). Hoisting the
    /// boxed promotion makes every path agree on the representation. No-op for locals that
    /// are not marked or already own an established cell.
    pub(crate) fn force_boxed_ref_cell(&mut self, name: &str, span: Option<Span>) {
        if !self.conditional_rebind_locals.contains(name) {
            return;
        }
        if self.ref_cell_owner_slot(name).is_some() {
            return;
        }
        self.promote_local_mixed_ref_cell(name, span);
    }

    /// Emits an idempotent promotion of an initialized local into an owned fallback ref-cell.
    ///
    /// A null-initialized or already-dynamic member of an explicit `$target =& $source` group is
    /// promoted into a `Mixed` cell so stores and reads can cross branches. A concrete member
    /// keeps its established payload representation.
    pub(crate) fn promote_local_ref_cell(&mut self, name: &str, span: Option<Span>) {
        if self.conditional_rebind_locals.contains(name) && self.ref_cell_owner_slot(name).is_none() {
            // A conditional-depth rebind participant must hold a boxed cell on every path;
            // a concrete typed promotion here would fix a raw representation that the other
            // path's metadata cannot honor.
            self.promote_local_mixed_ref_cell(name, span);
            return;
        }
        let current = self.local_type(name).codegen_repr();
        // A null-initialized (or already dynamic) local can later receive any value through the
        // alias. Promote it into a dynamically typed `Mixed` cell so a string, pointer or object
        // store does not reinterpret the previous payload. A concrete typed cell — a parameter
        // or an already-typed local — keeps its declared representation instead.
        let dynamic_group_cell = self.ref_cell_owner_slot(name).is_none()
            && self.ref_alias_groups.contains_key(name)
            && !self.caller_owned_component_locals.contains(name)
            && matches!(
                current,
                PhpType::Void | PhpType::Never | PhpType::Mixed | PhpType::Union(_)
            );
        if dynamic_group_cell {
            // This is the FIRST promotion: the predicate above requires that no owner exists.
            // Box the current view before creating the owner so every later group store and load
            // uses the dynamic representation. An existing owner keeps its established layout.
            self.promote_local_mixed_ref_cell(name, span);
            return;
        }
        self.promote_local_ref_cell_typed(name, span);
    }

    /// Promotes a local into a ref-cell using its current frame payload representation.
    fn promote_local_ref_cell_typed(&mut self, name: &str, span: Option<Span>) {
        let slot = self.declare_local(name, self.local_type(name));
        // An existing cell fixes its representation at first promotion. Re-derive from the
        // owner, never from a later value type: flipping a live tagged cell to boxed (or the
        // reverse) would make its stored payload unreadable.
        let fallback_ty = match self.ref_cell_owner_slot(name) {
            Some(owner) => self.builder.local_php_type(owner),
            None => self.builder.local_php_type(slot),
        };
        let owner_slot = self.declare_ref_cell_owner(name, fallback_ty.clone());
        // This slot's FINAL metadata shapes the cell at codegen: record it as the governing
        // slot so a later widening propagates to every name bound to the cell.
        self.ref_cell_governing.insert(name.to_string(), slot);
        self.builder.emit_with_effects(
            Op::PromoteLocalRefCell,
            Vec::new(),
            Some(Immediate::LocalSlotPair {
                first: slot,
                second: owner_slot,
            }),
            IrType::Void,
            fallback_ty,
            Ownership::NonHeap,
            Op::PromoteLocalRefCell.default_effects(),
            span,
        );
        self.mark_ref_bound_local(name);
        self.initialized_slots.insert(slot);
        self.initialized_slots.insert(owner_slot);
    }

    /// Promotes a typed property's copy-in/copy-out temporary, attaching the runtime metadata
    /// that lets a callee write enforce the property's declared type before coercing.
    pub(crate) fn promote_local_property_ref_cell(
        &mut self,
        name: &str,
        suffix: &str,
        type_code: u8,
        span: Option<Span>,
    ) {
        let slot = self.declare_local(name, self.local_type(name));
        let fallback_ty = self.builder.local_php_type(slot);
        let owner_slot = self.declare_ref_cell_owner(name, fallback_ty.clone());
        self.ref_cell_governing.insert(name.to_string(), slot);
        let suffix = self.intern_string(suffix);
        let immediate = Immediate::property_ref_cell(slot, owner_slot, suffix, type_code);
        self.builder.emit_with_effects(
            Op::PromoteLocalRefCell,
            Vec::new(),
            Some(immediate),
            IrType::Void,
            fallback_ty,
            Ownership::NonHeap,
            Op::PromoteLocalRefCell.default_effects(),
            span,
        );
        self.mark_ref_bound_local(name);
        self.initialized_slots.insert(slot);
        self.initialized_slots.insert(owner_slot);
    }

    /// Widens an ordinary local to the nullable tagged cell a `?int &$v` parameter reads.
    ///
    /// The callee holds the caller's storage and may write either admitted member (an int or
    /// null), so the slot must be the 16-byte `{payload, tag}` pair before its address is taken.
    /// Frame layout applies the widened representation to every access in the function, so the
    /// local's earlier concrete stores convert to tagged stores and its later reads observe the
    /// nullable parameter type. The checker reaches this only for a whole ordinary local whose
    /// current value is an int, a bool PHP coerces at the bind, or null.
    pub(crate) fn promote_local_tagged_ref_storage(&mut self, name: &str, tagged_ty: &PhpType) {
        if !self.has_local_slot(name) {
            return;
        }
        let slot = self.declare_local(name, self.local_type(name));
        self.builder.widen_local_storage_type(slot, tagged_ty.clone());
        self.set_local_type(name, tagged_ty.clone());
        self.ref_cell_governing.insert(name.to_string(), slot);
        self.tagged_ref_locals.insert(name.to_string());
    }

    /// Widens a concrete local to boxed `Mixed` storage, then promotes that storage to a
    /// durable heap reference cell suitable for an escaping by-reference parameter.
    pub(crate) fn promote_local_mixed_ref_cell(&mut self, name: &str, span: Option<Span>) {
        // The alias map is a MAY fact across branches; owner initialization is a MUST fact.
        // Promote before loading a narrowed view when an earlier alternative only declared
        // the owner, so this path publishes its cell and retires the raw value it replaces.
        let owner_needs_promotion = self.ref_cell_owner_slot(name)
            .is_some_and(|owner| !self.slot_is_initialized(owner));
        if self.is_ref_bound_local(name) && self.local_type(name).codegen_repr() == PhpType::Mixed
            && !owner_needs_promotion
        {
            return;
        }
        if !self.is_ref_bound_local(name) || owner_needs_promotion {
            // Frame layout applies the final slot representation to all earlier stores.
            // Widen the slot directly: reading it as a concrete value and boxing it again
            // would introduce an unnecessary conversion owner during reference promotion.
            let slot = self.declare_local(name, PhpType::Mixed);
            self.builder.widen_local_storage_type(slot, PhpType::Mixed);
            self.set_local_type(name, PhpType::Mixed);
            self.promote_local_ref_cell_typed(name, span);
            return;
        }
        if self.local_type(name).codegen_repr() != PhpType::Mixed {
            let source = self.load_local(name, span);
            let boxed = self.emit_value(
                Op::MixedBox,
                vec![source.value],
                None,
                PhpType::Mixed,
                Op::MixedBox.default_effects(),
                span,
            );
            // Final Mixed storage makes this narrower load an owned unbox. The new
            // box has already retained its payload, so retire the detached source view.
            // Ownership finalization prunes this release if the load stays borrowed.
            crate::ir_lower::ownership::release_if_owned(self, source, span);
            self.store_local(name, boxed, PhpType::Mixed, span);
        }
        if !self.is_ref_bound_local(name) {
            self.promote_local_ref_cell_typed(name, span);
        }
    }

    /// Binds one local name to the same ref-cell pointer as another local.
    pub(crate) fn alias_local_ref_cell(&mut self, target: &str, source: &str, span: Option<Span>) {
        if target == source {
            return;
        }
        // A TRUE rebind moves an already reference-bound name onto a different cell; a
        // first-time alias leaves the metadata query in charge (it reads the fresh slot and
        // owner the alias declares, exactly like clean main).
        let target_was_ref_bound = self.is_ref_bound_local(target);
        // A global declaration has no initialized local payload to promote. Its symbol owns
        // the boxed value, so a function-local alias borrows that stable writable address.
        if !self.in_main && self.local_uses_global_storage(source)
            && !self.local_uses_global_storage(target)
            && self.global_alias_type(source) == PhpType::Mixed
            && !self.should_load_from_eval_scope(source)
        {
            let global = self.intern_global_name(source);
            let address = self.emit_value(
                Op::LoadGlobalRefCell, Vec::new(), Some(Immediate::GlobalName(global)),
                PhpType::Pointer(None), Op::LoadGlobalRefCell.default_effects(), span,
            );
            self.bind_local_ref_cell_ptr(target, address, PhpType::Mixed, span);
            return;
        }
        // An existing reference can point into an object property whose payload remains raw.
        // Reboxing that shared cell here would make property reads treat a box as an object.
        let source_repr = self.local_type(source).codegen_repr();
        if !self.is_ref_bound_local(source)
            && (matches!(source_repr, PhpType::Object(_))
                || (self.eval_reference_snapshots && matches!(source_repr,
                    PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::TaggedScalar)))
        {
            self.promote_local_mixed_ref_cell(source, span);
        }
        // `is_ref_bound_local` is intentionally conservative across lowered
        // branches, so a source marked by a conditional predecessor may still
        // be raw on another runtime path. An idempotent promotion here gives
        // every alias operation a cell on all incoming paths.
        self.promote_local_ref_cell(source, span);
        // Re-read after promotion: a null/dynamic explicit-group source may now describe a Mixed
        // cell, while a concrete source keeps its representation. The target must use the actual
        // cell payload rather than the source's pre-alias view. The logical view can be wider
        // than the physical payload after a publication store: a member joining the group would
        // otherwise be declared with the published logical type while the shared cell is still
        // boxed, and its next store would compile the raw path into a boxed cell (measured
        // segfault). Slot and owner metadata therefore come from the physical payload
        // (`ref_cell_store_type`), while the logical view is preserved for `set_local_type`.
        let logical_source_ty = self.local_type(source);
        let source_ty = self.ref_cell_store_type(source, &logical_source_ty);
        self.clear_static_callable_local(target);
        self.clear_reflection_class_local(target);
        self.clear_reflection_function_local(target);
        self.clear_reflection_property_local(target);
        self.clear_reflection_method_local(target);
        self.clear_reflection_arg_array_local(target);
        self.clear_fiber_start_sig(target);
        // Declare the owner before retirement so the first syntactic binding also
        // releases an alias left by a previous execution of this loop body.
        let owner_pair = self.ref_cell_owner_slot(source).map(|source_owner| {
            let target_owner = self.declare_ref_cell_owner(target, source_ty.clone());
            (source_owner, target_owner)
        });
        self.release_replaced_local_before_ref_alias(target, span);
        let source_slot = self.declare_local(source, source_ty.clone());
        let target_slot = self.declare_local(target, source_ty.clone());
        self.set_local_type(target, logical_source_ty.clone());
        // A TRUE rebind moves the target onto the source's cell. Whole-frame slot metadata
        // cannot follow: the monotonic widening `set_local_type` applies keeps the abandoned
        // era's type, and retyping it to the new cell's type instead corrupts every earlier
        // era's lowering (measured: a pre-rebind `store_local`/`promote_local_ref_cell`
        // lowered against the retyped metadata miscompiled the abandoned cell's payload —
        // Greptile P1 "Rebinding damages earlier alias values", SHA 3d84dc5ef6). Record an
        // era-sequential override instead: later emission-time queries (`ref_cell_store_type`)
        // read it first and compile post-rebind stores against the cell the target points at
        // now, while whole-frame metadata keeps the sound monotonic widening every era's
        // codegen reads. First-time aliases record nothing: the metadata query already reads
        // the fresh slot and owner they declare. The override inherits the source's governing
        // slot: both names now point at the same cell, so a later widening of that slot
        // re-shapes the cell under both.
        let source_governing = self.ref_cell_governing.get(source).copied()
            .or_else(|| self.local_slots.get(source).copied());
        if let Some(governing) = source_governing {
            self.ref_cell_governing.insert(target.to_string(), governing);
        } else {
            self.ref_cell_governing.remove(target);
        }
        if target_was_ref_bound {
            let inherited = self.ref_cell_bindings.get(source).cloned();
            self.ref_cell_bindings.insert(target.to_string(),
                inherited.unwrap_or(source_ty.clone()));
        }
        self.builder.emit_with_effects(
            Op::AliasLocalRefCell,
            Vec::new(),
            Some(Immediate::LocalSlotPair {
                first: target_slot,
                second: source_slot,
            }),
            IrType::Void,
            logical_source_ty.clone(),
            Ownership::NonHeap,
            Op::AliasLocalRefCell.default_effects(),
            span,
        );
        self.mark_ref_bound_local(target);
        // An alias of a borrowed interior address is itself borrowed; a managed source clears
        // any interior marker a previous binding of this name left behind.
        if self.is_borrowed_element_ref_local(source) {
            self.mark_borrowed_element_ref_local(target);
        } else {
            self.borrowed_element_ref_locals.remove(target);
        }
        self.initialized_slots.insert(target_slot);
        if let Some((source_owner, target_owner)) = owner_pair {
            self.emit_void(
                Op::RetainLocalRefCell, Vec::new(),
                Some(Immediate::LocalSlotPair { first: source_owner, second: target_owner }),
                Op::RetainLocalRefCell.default_effects(), span,
            );
            self.initialized_slots.insert(target_owner);
        }
    }

    /// Binds `target` to a borrowed ref-cell pointer without acquiring allocation ownership.
    /// `value_type` describes the cell payload for subsequent alias loads and stores.
    ///
    /// Unlike `alias_local_ref_cell`, no hidden owner slot is created and no `ReleaseLocalRefCell`
    /// is emitted for `target` at scope exit. Managed properties and resolved reference-returning
    /// calls instead use the owning or adopting bind helpers.
    pub(crate) fn bind_local_ref_cell_ptr(
        &mut self,
        target: &str,
        cell_ptr: LoweredValue,
        value_type: PhpType,
        span: Option<Span>,
    ) {
        self.bind_ref_cell_ptr_impl(target, cell_ptr, value_type, false, false, span);
    }

    /// Retains a property cell before replacing the target, which may own the source object.
    pub(crate) fn bind_owned_local_ref_cell_ptr(
        &mut self,
        target: &str,
        cell_ptr: LoweredValue,
        value_type: PhpType,
        span: Option<Span>,
    ) {
        // The staged bind records value_type (the cell's authoritative payload — the property
        // or array-element type) in the era-sequential binding table, and the alias below
        // publishes it to the target, so post-rebind stores compile against the staged cell
        // without retyping whole-frame metadata (which corrupted earlier eras' lowering —
        // Greptile P1 "Rebinding damages earlier alias values", SHA 3d84dc5ef6).
        let staged = self.declare_synthetic_php_local(value_type.clone());
        self.bind_ref_cell_ptr_impl(&staged, cell_ptr, value_type.clone(), true, false, span);
        self.alias_local_ref_cell(target, &staged, span);
        self.release_ref_cell_owner(&staged, span);
    }

    /// Reserves the staging a reference assignment publishes before lowering its source.
    ///
    /// Only the hidden OWNER slot is declared here, because the staging local's storage type is
    /// not known until the transferred cell's payload type is. The owner slot is zero-initialized
    /// with every other ref-cell owner in the frame prologue, so publishing it in the unwind
    /// chain before anything can be adopted into it is a no-op for cleanup.
    pub(crate) fn predeclare_returned_ref_cell_staging(&mut self) -> (String, LocalSlotId) {
        let staged = self.next_synthetic_place_local_name();
        let owner = self.declare_ref_cell_owner(&staged, PhpType::Mixed);
        (staged, owner)
    }

    /// Adopts a transferred cell into staging whose owner is already published for unwinding.
    pub(crate) fn adopt_returned_ref_cell_into(
        &mut self,
        staged: &str,
        cell_ptr: LoweredValue,
        value_type: PhpType,
        span: Option<Span>,
    ) {
        self.bind_ref_cell_ptr_impl(staged, cell_ptr, value_type, true, true, span);
    }

    /// Binds a borrowed or owned cell, retiring the previous binding before publishing the new one.
    fn bind_ref_cell_ptr_impl(
        &mut self,
        target: &str,
        cell_ptr: LoweredValue,
        value_type: PhpType,
        owns_cell: bool,
        adopts_cell: bool,
        span: Option<Span>,
    ) {
        self.clear_static_callable_local(target);
        self.clear_fiber_start_sig(target);
        // Only a TRUE rebind (the name was already reference-bound) needs an era-sequential
        // override; a first-time bind leaves the metadata query in charge, which reads the
        // slot and owner this bind declares.
        let target_was_ref_bound = self.is_ref_bound_local(target);
        self.release_replaced_local_before_ref_alias(target, span);
        let target_slot = self.declare_local(target, value_type.clone());
        self.set_local_type(target, value_type.clone());
        // The transferred cell is external to this frame (property, element, call result):
        // no local slot governs its shape.
        self.ref_cell_governing.remove(target);
        if target_was_ref_bound {
            // The name now binds the transferred cell: record its authoritative payload type
            // so post-rebind emission-time queries compile against this cell, not the
            // abandoned one.
            self.ref_cell_bindings.insert(target.to_string(), value_type.clone());
        }
        let immediate = if owns_cell {
            let owner = self.declare_ref_cell_owner(target, value_type.clone());
            self.initialized_slots.insert(owner);
            Immediate::LocalSlotPair { first: target_slot, second: owner }
        } else {
            Immediate::LocalSlot(target_slot)
        };
        let op = if adopts_cell { Op::AdoptRefCellPtr } else { Op::BindRefCellPtr };
        self.builder.emit_with_effects(
            op,
            vec![cell_ptr.value],
            Some(immediate),
            IrType::Void,
            value_type,
            Ownership::NonHeap,
            op.default_effects(),
            span,
        );
        self.mark_ref_bound_local(target);
        // The caller marks an interior binding explicitly; a plain rebinding clears the marker
        // so a name reused for a managed cell is not treated as borrowed storage.
        self.borrowed_element_ref_locals.remove(target);
        self.initialized_slots.insert(target_slot);
    }

    /// Releases storage currently owned by a local before rebinding it as a ref alias.
    fn release_replaced_local_before_ref_alias(&mut self, name: &str, span: Option<Span>) {
        // Hidden owners start at zero but may hold a cell after a loop back-edge,
        // even before this name has been marked ref-bound during AST lowering.
        self.release_ref_cell_owner(name, span);
        if self.is_ref_bound_local(name) {
            return;
        }
        let Some(slot) = self.local_slots.get(name).copied() else {
            return;
        };
        if !self.initialized_slots.contains(&slot) {
            return;
        }
        // Retire the slot itself, avoiding a cleanup load whose representation may later widen.
        // The new cell has already been staged, so this may safely destroy the source object.
        self.release_stored_local_value_before_overwrite(name, slot, span);
    }

    /// Releases a promoted fallback ref-cell owner if the variable still owns one.
    pub(crate) fn release_ref_cell_owner(&mut self, name: &str, span: Option<Span>) {
        let Some(owner_slot) = self.ref_cell_owner_slot(name) else {
            return;
        };
        let owner_ty = self.builder.local_php_type(owner_slot);
        self.invalidate_callable_facts_after_user_code(
            Op::ReleaseLocalRefCell,
            &[],
            Some(&Immediate::LocalSlot(owner_slot)),
            Op::ReleaseLocalRefCell.default_effects(),
        );
        self.builder.emit_with_effects(
            Op::ReleaseLocalRefCell,
            Vec::new(),
            Some(Immediate::LocalSlot(owner_slot)),
            IrType::Void,
            owner_ty,
            Ownership::NonHeap,
            Op::ReleaseLocalRefCell.default_effects(),
            span,
        );
    }

    /// Returns whether a value producer owns storage duplicated by a retaining consumer.
    pub(crate) fn value_is_owning_temporary(&self, value: LoweredValue) -> bool {
        // While a container write BORROWS its value operand, nothing in that write may treat
        // the value as a temporary it owns — neither the release afterwards nor any coercion
        // along the way. The `??=` result temp is the case: the slot keeps the reference and
        // hands it to the expression's consumer, so a write that consumed it left the cell at
        // zero while the container still pointed at it.
        if self.write_operand_is_borrowed {
            return false;
        }
        let php_type = self.builder.value_php_type(value.value);
        if !value.ir_type.is_refcounted_storage()
            && !Ownership::php_type_needs_lifetime_tracking(&php_type)
        {
            return false;
        }
        if matches!(
            self.builder.value_defining_instruction(value.value)
                .and_then(|inst| inst.immediate.as_ref()),
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::MixedCellPromoteToHash(_)
                    | crate::ir::RuntimeCallTarget::MixedCellPromoteAttachedToHash(_),
            ))
        ) {
            // This helper installs the hash in an owned Mixed cell and returns only a borrow of
            // that cell's payload. Unlike ArrayFetchForWrite, the generic RuntimeCall fallback
            // must not turn that borrow into a release obligation at the builtin call boundary.
            return false;
        }
        if self.value_is_owning_builtin_temporary(value.value) {
            return true;
        }
        if self.builder.value_defining_op(value.value) == Some(Op::LoadStaticProperty)
            && self.builder.value_ownership(value.value) == Ownership::Owned
        {
            return true;
        }
        if self.builder.value_ownership(value.value) == Ownership::Owned
            && self.builder.value_defining_op(value.value) == Some(Op::MixedUnbox)
            && (php_type.codegen_repr() == PhpType::Callable || php_type.is_refcounted())
        {
            // Callable and object coercion extract and retain a payload from physical Mixed
            // storage. Only a producer that asked for `Owned` claims that lease; every other
            // `MixedUnbox` stays the borrowed projection its consumers expect.
            return true;
        }
        if self.builder.value_defining_op(value.value) == Some(Op::NormalizeCallable)
            && self.builder.value_ownership(value.value) == Ownership::Owned
        {
            // A normalized descriptor carries its own lease (a retained selected descriptor
            // or a freshly built one), released after the call or store that consumes it.
            return true;
        }
        if self.value_is_owned_temp_load(value.value) {
            return true;
        }
        if self.value_is_owned_unboxed_local_load(value.value) {
            return true;
        }
        if self.value_is_owning_mixed_unbox(value.value) {
            return true;
        }
        if self.value_is_owning_mixed_string_cast(value.value) {
            return true;
        }
        if self.value_is_owning_array_cast(value.value) {
            return true;
        }
        if self.value_is_owning_container_read(value.value) {
            return true;
        }
        if self.value_is_owned_index_read_temp(value) {
            return true;
        }
        if self.value_is_borrowed_user_call_result(value.value) {
            return false;
        }
        if matches!(
            self.builder.value_defining_op(value.value),
            Some(Op::PropGet | Op::DynamicPropGet | Op::NullsafePropGet)
        ) && matches!(php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        {
            return true;
        }
        // By-value foreach binds either an owned current value or an owned boxed
        // Mixed key. Concrete `Str` values are the exception: like `ArrayGet`
        // string results they borrow the source container's payload, so treating
        // them as owning would free the array's string block out from under it.
        match self.builder.value_defining_op(value.value) {
            Some(Op::IterCurrentValue) => {
                return !matches!(php_type.codegen_repr(), PhpType::Str);
            }
            Some(Op::IterCurrentKey) => return true,
            _ => {}
        }
        matches!(
            self.builder.value_defining_op(value.value),
                Some(
                    Op::Acquire
                    | Op::EnsureOwned
                    | Op::IToStr
                    | Op::FToStr
                    | Op::BoolToStr
                    | Op::ResourceToStr
                    | Op::MixedBox
                    | Op::MixedClone
                    | Op::LoadRefCellValue
                    | Op::ArrayToMixed
                    | Op::ArrayToPointerWords
                    | Op::HashToMixed
                    | Op::InvokerRefArg
                    | Op::MixedNumericBinop
                    | Op::MixedMinMax
                    | Op::StrIncDec
                    | Op::ICheckedAdd
                    | Op::ICheckedSub
                    | Op::ICheckedMul
                    | Op::ICheckedPow
                    | Op::MixedCastString
                    | Op::StrConcat
                    | Op::StrAppend
                    | Op::StrPersist
                    | Op::StrInterpolate
                    | Op::ArrayNew
                    | Op::HashNew
                    | Op::ArrayCloneShallow
                    | Op::HashCloneShallow
                    | Op::ArrayUnion
                    | Op::HashUnion
                    | Op::ArrayHashUnion
                    | Op::HashArrayUnion
                    | Op::ArrayToHash
                    | Op::ObjectNew
                    | Op::EvalObjectNew
                    | Op::ObjectCloneShallow
                    | Op::DynamicObjectNew
                    | Op::DynamicObjectNewMixed
                    | Op::DynamicObjectNewWithoutConstructorMixed
                    | Op::ClosureNew
                    // Binding creates a fresh descriptor that owns its receiver capture.
                    | Op::ClosureBind
                    | Op::FirstClassCallableNew
                    | Op::CallableValueNew
                    | Op::NormalizeCallable
                    | Op::CallableArrayNew
                    | Op::BufferNew
                    | Op::GeneratorNew
                    | Op::CatchBind
                    // `yield`/`yield from` return owned Mixed cells (the sent
                    // value from `__rt_gen_suspend`, the delegated return from
                    // `__rt_gen_delegate`); a discarded result must be released.
                    | Op::GeneratorYield
                    | Op::GeneratorYieldFrom
                    | Op::Call
                    | Op::FunctionVariantCall
                    | Op::EvalLiteralCall
                    | Op::EvalFunctionCall
                    | Op::EvalFunctionCallArray
                    | Op::EvalConstantFetch
                    | Op::EvalConstantFetchOrGlobal
                    | Op::EvalStaticMethodCall
                    | Op::RuntimeCall
                    | Op::ExternCall
                    | Op::MethodCall
                    | Op::NullsafeMethodCall
                    | Op::StaticMethodCall
                    | Op::ClosureCall
                    | Op::CallableDescriptorInvoke
                    | Op::ExprCall
                    | Op::PipeCall
                    | Op::IteratorMethodCall
                    | Op::SplRuntimeCall
                    | Op::FiberRuntimeCall
            )
        )
    }

    /// Publishes lowering's owning-temporary proof into final EIR ownership metadata.
    ///
    /// Ordinary local loads stay conservative because their provisional ownership is
    /// repaired separately after final slot widening. One-shot `OwnedTemp` loads are
    /// exact and can be promoted along with non-load producers. String results stay
    /// conservative because `Owned` cannot distinguish heap strings from concat scratch
    /// storage; their Mixed-box transfer remains classified by the string-specific path.
    pub(crate) fn finalize_value_ownership_metadata(&mut self) {
        let owned_values = (0..self.builder.value_count())
            .filter_map(|raw| {
                let value = ValueId::from_raw(raw as u32);
                if self.builder.value_ownership(value) != Ownership::MaybeOwned {
                    return None;
                }
                if self.builder.value_php_type(value).codegen_repr() == PhpType::Str {
                    return None;
                }
                let op = self.builder.value_defining_op(value);
                if matches!(op, Some(Op::LoadLocal | Op::LoadStaticLocal | Op::LoadRefCell))
                    && !self.value_is_owned_temp_load(value)
                {
                    return None;
                }
                let lowered = LoweredValue {
                    value,
                    ir_type: self.builder.value_type(value),
                };
                self.value_is_owning_temporary(lowered).then_some(value)
            })
            .collect::<Vec<_>>();
        for value in owned_values {
            self.builder.set_value_ownership(value, Ownership::Owned);
        }
    }

    /// Returns whether a user-call result can alias a borrowed visible argument.
    ///
    /// Callee-owned entry shadows and by-value reads from reference parameters return independent owners.
    /// Boxing a by-value string into Mixed also creates an independent result cell.
    /// Other refcounted parameters may forward a borrowed argument, or transfer
    /// the owner of a temporary argument through the call. Only plain function calls use this
    /// summary rule. Method and static-method boundaries normalize their by-value results to
    /// independent owners, including strings borrowed from a caller argument.
    fn value_is_borrowed_user_call_result(&self, result: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(result) else {
            return false;
        };
        if inst.op != Op::Call {
            return false;
        }
        let Some(Immediate::Data(function_id)) = inst.immediate else {
            return false;
        };
        let Some(function_name) = self.data.function_names.get(function_id.as_raw() as usize)
        else {
            return false;
        };
        if matches!(self.builder.value_php_type(result).codegen_repr(), PhpType::Object(_))
            && self.functions.get(function_name).is_some_and(|sig| !sig.by_ref_return)
        {
            return false;
        }
        let Some(return_alias) = self.return_alias_summaries.function(function_name) else {
            return false;
        };
        inst.operands
            .iter()
            .enumerate()
            .any(|(parameter_index, argument)| {
                if self.functions.get(function_name)
                    .is_some_and(|signature| {
                        signature.returned_parameter_has_independent_owner(parameter_index)
                            || (!signature.by_ref_return
                                && !signature.ref_params.get(parameter_index).copied().unwrap_or(false)
                                && signature.return_type.codegen_repr() == PhpType::Mixed
                                && signature.params.get(parameter_index).is_some_and(|(_, ty)| {
                                    ty.codegen_repr() == PhpType::Str
                                }))
                    })
                    || !return_alias.proven_aliases_parameter(parameter_index)
                    || !self.call_result_may_alias_arg(*argument, result)
                {
                    return false;
                }
                !self.call_argument_is_caller_temporary(*argument)
            })
    }

    /// Returns whether a call argument is a temporary the caller owns, so a callee that hands
    /// it straight back transfers that owner through its result.
    ///
    /// A plain load of a PHP local reads as an owning temporary, but that answer is
    /// PROVISIONAL: it exists so a later store can widen the slot, and the argument's own
    /// release is repaired at builder finalization. The caller owes no release on the load
    /// itself — the local's lifetime covers it — so for the question here it is the wrong
    /// answer. Taking it made the caller release a class-typed value the callee handed back at
    /// `+0` (issue #1203). A freshly built operand is not a local load and still refuses, which
    /// is what #486 needs. A concrete string projected from final Mixed storage is the
    /// exception: its cast detached an owned string, whose lease flows through a passthrough.
    ///
    /// A string view a builtin returned into its argument (`dirname($path)`, `trim($s)`) owns
    /// nothing of its own: it is a caller temporary only when its source is. Counting the view
    /// itself made the caller release `same(dirname($path))`'s result, whose pointer is the
    /// base of `$path`'s block, and free the caller's string.
    pub(crate) fn call_argument_is_caller_temporary(&self, argument: ValueId) -> bool {
        if let Some(sources) = self.borrowed_string_view_sources(argument) {
            return sources
                .into_iter()
                .any(|source| self.call_argument_is_caller_temporary(source));
        }
        let lowered = LoweredValue {
            value: argument,
            ir_type: self.builder.value_type(argument),
        };
        self.value_is_owning_temporary(lowered)
            && (!self.value_is_owned_unboxed_local_load(argument)
                || self.builder.value_php_type(argument).codegen_repr() == PhpType::Str)
    }

    /// Returns the lifetime-tracked operands of a string a runtime builtin returned without
    /// owning it (a view into, or an alias of, its arguments), or `None` for any other value.
    fn borrowed_string_view_sources(&self, value: ValueId) -> Option<Vec<ValueId>> {
        if self.builder.value_php_type(value).codegen_repr() != PhpType::Str {
            return None;
        }
        let inst = self.builder.value_defining_instruction(value)?;
        if inst.op != Op::RuntimeCall {
            return None;
        }
        let target = match inst.immediate {
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target)))
            | Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ProfiledFunction {
                target,
                ..
            })) => target,
            _ => return None,
        };
        if !matches!(
            target.result_ownership(),
            crate::builtins::semantics::BuiltinResultOwnership::MayAliasArguments
                | crate::builtins::semantics::BuiltinResultOwnership::Borrowed
                | crate::builtins::semantics::BuiltinResultOwnership::Aliases(_)
        ) {
            return None;
        }
        Some(
            inst.operands
                .iter()
                .copied()
                .filter(|operand| {
                    Ownership::php_type_needs_lifetime_tracking(&self.builder.value_php_type(*operand))
                })
                .collect(),
        )
    }

    /// Returns whether a call result can legally reuse one argument's refcounted payload.
    ///
    /// This is the conservative check used on the *may-alias* path (a callee whose
    /// summary is `Unknown` or only possibly returns the parameter). A freshly boxed
    /// checked-arithmetic operand is excluded here: without a proof that the callee
    /// hands it back, the caller must still release that owning temporary after the
    /// call, or it leaks once per call (issue #486). When the callee is *proven* to
    /// return the parameter, callers use [`Self::arg_and_result_types_can_alias`]
    /// instead, which admits those fresh boxes (issue #604).
    pub(crate) fn call_result_may_alias_arg(&self, argument: ValueId, result: ValueId) -> bool {
        if matches!(
            self.builder.value_defining_op(argument),
            Some(
                Op::MixedNumericBinop
                    | Op::MixedMinMax
                    | Op::StrIncDec
                    | Op::ICheckedAdd
                    | Op::ICheckedSub
                    | Op::ICheckedMul
                    | Op::ICheckedPow
            )
        ) {
            return false;
        }
        self.arg_and_result_types_can_alias(argument, result)
    }

    /// Returns whether the argument and result runtime types permit a shared payload.
    ///
    /// This is the pure type-compatibility half of [`Self::call_result_may_alias_arg`],
    /// without the fresh-arithmetic-box exclusion. It is consulted on the proven-return
    /// path: a callee proven to return this parameter (`return $x;`) genuinely hands the
    /// same box straight back even when the argument was a freshly boxed `$i + 1`, so the
    /// caller must not also release it as an argument temporary (issue #604).
    pub(crate) fn arg_and_result_types_can_alias(
        &self,
        argument: ValueId,
        result: ValueId,
    ) -> bool {
        let argument_type = self.builder.value_php_type(argument);
        let result_type = self.builder.value_php_type(result);
        // A declared PHP array has boxed storage, but its container cannot be the
        // object, string or callable passed to the call. Array children own their
        // references separately, so they do not justify keeping that argument alive.
        let may_contain_array_payload = |ty: &PhpType| matches!(
            ty.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Mixed
        );
        if (argument_type.is_php_array() && !may_contain_array_payload(&result_type))
            || (result_type.is_php_array() && !may_contain_array_payload(&argument_type))
        {
            return false;
        }
        let argument_type = argument_type.codegen_repr();
        let result_type = result_type.codegen_repr();
        if !Ownership::php_type_needs_lifetime_tracking(&argument_type)
            || !Ownership::php_type_needs_lifetime_tracking(&result_type)
        {
            return false;
        }
        match (&argument_type, &result_type) {
            (PhpType::Mixed | PhpType::Union(_), _)
            | (_, PhpType::Mixed | PhpType::Union(_)) => true,
            (PhpType::Object(_), PhpType::Object(_)) => true,
            (PhpType::Array(_), PhpType::Array(_)) => true,
            (
                PhpType::AssocArray { .. },
                PhpType::AssocArray { .. } | PhpType::Array(_) | PhpType::Iterable,
            ) => true,
            (
                PhpType::Iterable,
                PhpType::Iterable
                | PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_),
            ) => true,
            (PhpType::Array(_) | PhpType::Object(_), PhpType::Iterable) => true,
            (PhpType::Str, PhpType::Str) => true,
            (PhpType::Callable, PhpType::Callable) => true,
            (PhpType::Buffer(_), PhpType::Buffer(_)) => true,
            _ => argument_type == result_type,
        }
    }

    /// Returns whether the value is an owning read from a one-shot hidden expression temp.
    ///
    /// Argument-evaluation ledgers deliberately expose a borrowed read while the slot owns
    /// the retained lease. That explicit metadata is authoritative until the ledger takes
    /// the slot, so coercion and staging must not consume the borrowed read independently.
    pub(crate) fn value_is_owned_temp_load(&self, value: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(value) else {
            return false;
        };
        if inst.op != Op::LoadLocal {
            return false;
        }
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
            return false;
        };
        self.builder.local_kind(slot) == LocalKind::OwnedTemp
            && self.builder.value_ownership(value) != Ownership::Borrowed
    }

    /// Returns whether a concrete local heap load may require an owned-unbox release.
    ///
    /// Later source-order stores can widen the final frame slot after this load has
    /// already been lowered. Array/hash/object/iterable loads are therefore treated as
    /// provisional owners; builder finalization removes their emitted releases if the
    /// slot stays concrete. String and callable loads use the eager answer because assignment has
    /// a separate move-vs-retain decision that cannot be repaired by pruning a release.
    ///
    /// Callers that *publish* the pointer without consuming the local's ownership
    /// (notably `throw $e`) must still retain: the slot remains an owner after the load.
    pub(crate) fn value_is_owned_unboxed_local_load(&self, value: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(value) else {
            return false;
        };
        if !matches!(inst.op, Op::LoadLocal | Op::LoadStaticLocal) {
            return false;
        }
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
            return false;
        };
        if !matches!(
            self.builder.local_kind(slot),
            LocalKind::PhpLocal | LocalKind::StaticLocal
        ) {
            return false;
        }
        let storage_type = self.builder.local_php_type(slot).codegen_repr();
        let result_type = self.builder.value_php_type(value).codegen_repr();
        if matches!(
            result_type,
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
                | PhpType::Iterable
        ) {
            return true;
        }
        matches!(storage_type, PhpType::Mixed | PhpType::Union(_))
            && matches!(result_type, PhpType::Str | PhpType::Callable)
    }

    /// Returns whether a `MixedUnbox` already handed back a reference of its own.
    ///
    /// Unless explicitly borrowed, `lower_mixed_unbox` retains the extracted payload.
    /// Reading an owning result as a borrow made the store that
    /// consumes it acquire a second reference, which the single slot release in the epilogue
    /// never balanced — the unboxed object, and the whole subtree it owns, stayed alive for the
    /// rest of the process.
    ///
    /// Typed assignments take owned payloads. Exact-class write dispatch deliberately lends
    /// its receiver from a still-published box and must retain that borrowed distinction.
    fn value_is_owning_mixed_unbox(&self, value: ValueId) -> bool {
        self.builder.value_defining_op(value) == Some(Op::MixedUnbox)
            && self.builder.value_ownership(value) != Ownership::Borrowed
    }

    /// Returns whether a generic cast owns a detached Mixed string or an object method result.
    pub(crate) fn value_is_owning_mixed_string_cast(&self, value: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(value) else {
            return false;
        };
        if inst.op != Op::Cast || inst.immediate != Some(Immediate::CastTarget(IrType::Str)) {
            return false;
        }
        let Some(source) = inst.operands.first().copied() else {
            return false;
        };
        matches!(
            self.builder.value_php_type(source).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_)
        )
    }

    /// Returns whether an array cast produced fresh or freshly boxed owning storage.
    fn value_is_owning_array_cast(&self, value: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(value) else {
            return false;
        };
        inst.op == Op::Cast
            && matches!(
                inst.immediate,
                Some(Immediate::CastTarget(IrType::Heap(
                    crate::ir::IrHeapKind::Hash | crate::ir::IrHeapKind::Mixed
                )))
            )
    }

    /// Returns whether a retained local/global store should release its source value.
    pub(crate) fn value_needs_release_after_retaining_store(&self, value: LoweredValue) -> bool {
        self.value_needs_release_after_use(value)
    }

    /// Includes local-load conversions without claiming their ownership can move.
    ///
    /// A later store or eval barrier can widen a local to Mixed after a consumer is lowered.
    /// Reading it then allocates a detached string or retains its callable payload. Conversely,
    /// a concrete slot read as Mixed allocates a fresh box. Emit provisional cleanup and let
    /// finalization prune it when the final storage instead lends the value.
    pub(crate) fn value_needs_release_after_use(&self, value: LoweredValue) -> bool {
        if self.write_operand_is_borrowed {
            return false;
        }
        if self.value_is_owning_temporary(value) {
            return true;
        }
        // A `char*` extern return is copied into an owned PHP string by
        // `__rt_cstr_to_str`, so an extern string handed straight to another call must be
        // released after that call. String temporaries are excluded from the generic
        // owning-temporary proof (concat scratch shares the same representation), which
        // otherwise leaked one copy per bridge call.
        if self.builder.value_defining_op(value.value) == Some(Op::ExternCall)
            && self.builder.value_php_type(value.value).codegen_repr() == PhpType::Str
        {
            return true;
        }
        let result_type = self.builder.value_php_type(value.value).codegen_repr();
        if !matches!(result_type, PhpType::Str | PhpType::Callable | PhpType::Mixed) {
            return false;
        }
        let Some(inst) = self.builder.value_defining_instruction(value.value) else {
            return false;
        };
        // A byte view owns no allocation, but a later argument can replace its source.
        // Preserve source-evaluation pinning; backend release skips the borrowed view itself.
        if inst.op == Op::StrCharAt { return true; }
        if !matches!(inst.op, Op::LoadLocal | Op::LoadStaticLocal) {
            return false;
        }
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
            return false;
        };
        matches!(self.builder.local_kind(slot), LocalKind::PhpLocal | LocalKind::StaticLocal)
            && (result_type != PhpType::Mixed
                || crate::ir::local_load_coercion_owns_result(
                    &self.builder.local_php_type(slot), &result_type,
                ))
    }

    /// Returns whether a container read now owns a caller reference.
    fn value_is_owning_container_read(&self, value: ValueId) -> bool {
        let php_type = self.builder.value_php_type(value);
        let php_type = php_type.codegen_repr();
        let op = self.builder.value_defining_op(value);
        // Callable is lifetime-tracked outside PhpType::is_refcounted(), but indexed/hash
        // reads retain its runtime descriptor just like other owned heap payloads. Classify
        // that result as owning so a retaining local store drops the read's temporary owner.
        (matches!(php_type, PhpType::Mixed | PhpType::Union(_) | PhpType::Callable)
            || (php_type.is_refcounted() && php_type != PhpType::Str))
            && matches!(
                op,
                Some(
                    Op::ArrayGet
                        | Op::ArrayGetForWrite
                        | Op::HashGet
                        | Op::HashGetSilent
                        | Op::HashGetForWrite
                )
            )
    }

    /// Returns whether an index-read receiver is itself an owned intermediate
    /// produced by an index read, i.e. the inner step of a chained subscript
    /// read such as `$a[$i][$j]`.
    ///
    /// Container reads of refcounted or boxed-Mixed elements return a +1 caller
    /// reference (the `array_get`/`hash_get` emitters incref pointer payloads and
    /// box Mixed cells), so when that result is consumed directly as the receiver
    /// of another index read there is no local slot whose release machinery would
    /// ever drop the reference — the consuming read must release it explicitly.
    /// String results are excluded: they are borrowed pointers into the container
    /// payload and carry no reference of their own.
    pub(crate) fn value_is_owned_index_read_temp(&self, value: LoweredValue) -> bool {
        let php_type = self.builder.value_php_type(value.value).codegen_repr();
        if !(matches!(php_type, PhpType::Mixed | PhpType::Union(_))
            || (php_type.is_refcounted() && php_type != PhpType::Str))
        {
            return false;
        }
        matches!(
            self.builder.value_defining_op(value.value),
            Some(
                Op::ArrayGet
                    | Op::ArrayGetSilent
                    | Op::ArrayGetForWrite
                    | Op::HashGet
                    | Op::HashGetSilent
                    | Op::HashGetForWrite
                    | Op::ArrayGetMixedKey
                    | Op::ArrayGetMixedKeySilent
            )
        )
    }

    /// Returns true for typed builtin calls whose result is newly allocated for the caller.
    fn value_is_owning_builtin_temporary(&self, value: ValueId) -> bool {
        let Some(inst) = self.builder.value_defining_instruction(value) else {
            return false;
        };
        match inst.immediate {
            Some(Immediate::I64(selector)) if inst.op == Op::CoreBuiltin => {
                crate::ir::CoreBuiltinOp::from_i64(selector).is_some_and(|operation| {
                    matches!(
                        operation.result_ownership(),
                        crate::builtins::semantics::BuiltinResultOwnership::Fresh
                    )
                })
            }
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::ArrayFetchForWrite
                    | crate::ir::RuntimeCallTarget::PropertyHashFetchForWrite
                    | crate::ir::RuntimeCallTarget::PropertyHashRead
                    | crate::ir::RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
                    | crate::ir::RuntimeCallTarget::PendingAppendFetchForWrite
                    | crate::ir::RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed,
            )) => matches!(inst.result_php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)),
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))) => {
                matches!(
                    target.result_ownership(),
                    crate::builtins::semantics::BuiltinResultOwnership::Fresh
                )
            }
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Pcntl(target))) => {
                matches!(
                    target.result_ownership(),
                    crate::builtins::semantics::BuiltinResultOwnership::Fresh
                )
            }
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. },
            )) => matches!(
                target.result_ownership(),
                crate::builtins::semantics::BuiltinResultOwnership::Fresh
            ),
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::UnaryString(_)
                | crate::ir::RuntimeCallTarget::StringOffsetSet
                | crate::ir::RuntimeCallTarget::PositionalImplode,
            )) => true,
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ArrayUnpackToHash)) => true,
            Some(Immediate::Data(name_id) | Immediate::ProfiledData { data: name_id, .. })
                if inst.op == Op::LanguageConstructCall => self
                .data
                .function_names
                .get(name_id.as_raw() as usize)
                .is_some_and(|name| php_symbol_key(name.trim_start_matches('\\')) == "eval"),
            _ => false,
        }
    }

    /// Returns true when straight-line callable binding metadata is safe for a local.
    pub(crate) fn can_track_static_callable_local(&self, name: &str) -> bool {
        let kind = self
            .local_kinds
            .get(name)
            .copied()
            .unwrap_or(LocalKind::PhpLocal);
        !self.uses_global_storage(name, kind) && kind == LocalKind::PhpLocal
    }

    /// Records that a PHP local currently holds a compile-time-known callable.
    pub(crate) fn bind_static_callable_local(&mut self, name: &str, target: StaticCallableBinding) {
        let top_level_program_global = self.in_main
            && self.all_global_var_names.contains(name)
            && self
                .local_kinds
                .get(name)
                .copied()
                .unwrap_or(LocalKind::PhpLocal)
                == LocalKind::PhpLocal;
        if self.can_track_static_callable_local(name) || top_level_program_global {
            self.static_callable_local_epochs
                .entry(name.to_string())
                .or_default();
            self.static_callable_locals.insert(name.to_string(), target);
        }
    }

    /// Returns the compile-time callable currently associated with a local, if any.
    pub(crate) fn static_callable_local(&self, name: &str) -> Option<StaticCallableBinding> {
        self.static_callable_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a statically-known `ReflectionClass` object.
    pub(crate) fn bind_reflection_class_local(&mut self, name: &str, reflected_class: String) {
        if self.can_track_static_callable_local(name) {
            self.reflection_class_locals
                .insert(name.to_string(), reflected_class);
        }
    }

    /// Returns the reflected class associated with a local `ReflectionClass`, if known.
    pub(crate) fn reflection_class_local(&self, name: &str) -> Option<String> {
        self.reflection_class_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a statically-known `ReflectionFunction`.
    pub(crate) fn bind_reflection_function_local(
        &mut self,
        name: &str,
        reflected_function: String,
    ) {
        if self.can_track_static_callable_local(name) {
            self.reflection_function_locals
                .insert(name.to_string(), reflected_function);
        }
    }

    /// Returns the reflected function associated with a local `ReflectionFunction`.
    pub(crate) fn reflection_function_local(&self, name: &str) -> Option<String> {
        self.reflection_function_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a statically-known `ReflectionProperty` object.
    pub(crate) fn bind_reflection_property_local(
        &mut self,
        name: &str,
        reflected_class: String,
        reflected_property: String,
    ) {
        if self.can_track_static_callable_local(name) {
            self.reflection_property_locals
                .insert(name.to_string(), (reflected_class, reflected_property));
        }
    }

    /// Returns the reflected class/property associated with a local `ReflectionProperty`.
    pub(crate) fn reflection_property_local(&self, name: &str) -> Option<(String, String)> {
        self.reflection_property_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a statically-known `ReflectionMethod` object.
    pub(crate) fn bind_reflection_method_local(
        &mut self,
        name: &str,
        reflected_class: String,
        reflected_method: String,
    ) {
        if self.can_track_static_callable_local(name) {
            self.reflection_method_locals
                .insert(name.to_string(), (reflected_class, reflected_method));
        }
    }

    /// Returns the reflected class/method associated with a local `ReflectionMethod`.
    pub(crate) fn reflection_method_local(&self, name: &str) -> Option<(String, String)> {
        self.reflection_method_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a safe static argument array for reflection.
    pub(crate) fn bind_reflection_arg_array_local(&mut self, name: &str, args: Vec<Expr>) {
        if self.can_track_static_callable_local(name) {
            self.reflection_arg_array_locals
                .insert(name.to_string(), args);
        }
    }

    /// Returns the static reflection argument array associated with a local.
    pub(crate) fn reflection_arg_array_local(&self, name: &str) -> Option<Vec<Expr>> {
        self.reflection_arg_array_locals.get(name).cloned()
    }

    /// Records that a PHP local currently holds a Fiber with a known callback signature.
    pub(crate) fn bind_fiber_start_sig(&mut self, name: &str, sig: FunctionSig) {
        if self.can_track_static_callable_local(name) {
            self.fiber_start_sigs.insert(name.to_string(), sig);
        }
    }

    /// Returns the Fiber callback start signature currently associated with a local.
    pub(crate) fn fiber_start_sig_for_local(&self, name: &str) -> Option<FunctionSig> {
        self.fiber_start_sigs.get(name).cloned()
    }

    /// Returns the known Fiber callback start signature returned by a function.
    pub(crate) fn fiber_return_sig(&self, name: &str) -> Option<FunctionSig> {
        self.fiber_return_sigs.get(name).cloned()
    }

    /// Returns a user function's signature with the parameter storage its compiled body reads.
    ///
    /// Argument lowering must use this instead of `functions`, whose untyped parameters carry
    /// the type the checker specialized from the calls it saw.
    pub(crate) fn user_function_call_signature(&self, name: &str) -> Option<FunctionSig> {
        self.functions.get(name).map(|signature| {
            crate::ir_lower::function::user_function_call_signature(
                name,
                signature,
                self.callable_param_sigs,
            )
        })
    }

    /// Returns the specialized signature inferred for a callable parameter in this scope.
    ///
    /// A record the checker degraded because the callbacks that reach the parameter disagree
    /// (or can come from callers it cannot see) answers `None`, exactly like a parameter that
    /// never had one: the invocation then takes the dynamic path.
    pub(crate) fn callable_param_signature(&self, name: &str) -> Option<&FunctionSig> {
        self.callable_param_sigs
            .get(&(self.owner_name.clone(), name.to_string()))
            .filter(|sig| !sig.is_opaque_callable())
    }

    /// Invalidates one local's callable association after a known mutation.
    ///
    /// This advances the mutation generation. CFG joins that only discard flow-sensitive facts
    /// must use `clear_static_callable_locals` instead.
    pub(crate) fn clear_static_callable_local(&mut self, name: &str) {
        self.static_callable_locals.remove(name);
        let epoch = self
            .static_callable_local_epochs
            .entry(name.to_string())
            .or_default();
        *epoch = epoch.saturating_add(1);
    }

    /// Captures the straight-line callable facts at a control-flow split.
    pub(crate) fn static_callable_locals_snapshot(
        &self,
    ) -> HashMap<String, StaticCallableBinding> {
        self.static_callable_locals.clone()
    }

    /// Captures per-local mutation generations alongside callable flow facts.
    pub(crate) fn static_callable_local_epochs_snapshot(&self) -> HashMap<String, u64> {
        self.static_callable_local_epochs.clone()
    }

    /// Restores entry closure facts that no executable path in a lowered region mutated.
    ///
    /// Try/catch lowering clears all flow-sensitive callable facts at its handler and join. That
    /// conservative clear must not erase an unchanged closure's compile-time function identity,
    /// because a later explicit `Closure::bind` scope needs that identity to clone the function
    /// with the requested lexical access class. Mutation epochs distinguish those CFG clears from
    /// stores, unsets, and reference rebindings, all of which clear one named local directly.
    pub(crate) fn restore_unchanged_static_closure_locals(
        &mut self,
        mut snapshot: HashMap<String, StaticCallableBinding>,
        epochs: &HashMap<String, u64>,
    ) {
        snapshot.retain(|name, target| {
            matches!(target, StaticCallableBinding::Closure { .. })
                && self.static_callable_local_epochs.get(name).copied().unwrap_or(0)
                    == epochs.get(name).copied().unwrap_or(0)
        });
        self.static_callable_locals = snapshot;
    }

    /// Restores the callable facts for one control-flow arm or completed join.
    pub(crate) fn restore_static_callable_locals(
        &mut self,
        snapshot: HashMap<String, StaticCallableBinding>,
    ) {
        self.static_callable_locals = snapshot;
    }

    /// Clears the compile-time `ReflectionClass` association for one local.
    pub(crate) fn clear_reflection_class_local(&mut self, name: &str) {
        self.reflection_class_locals.remove(name);
    }

    /// Clears the compile-time `ReflectionFunction` association for one local.
    pub(crate) fn clear_reflection_function_local(&mut self, name: &str) {
        self.reflection_function_locals.remove(name);
    }

    /// Clears the compile-time `ReflectionProperty` association for one local.
    pub(crate) fn clear_reflection_property_local(&mut self, name: &str) {
        self.reflection_property_locals.remove(name);
    }

    /// Clears the compile-time `ReflectionMethod` association for one local.
    pub(crate) fn clear_reflection_method_local(&mut self, name: &str) {
        self.reflection_method_locals.remove(name);
    }

    /// Clears the compile-time reflection argument-array association for one local.
    pub(crate) fn clear_reflection_arg_array_local(&mut self, name: &str) {
        self.reflection_arg_array_locals.remove(name);
    }

    /// Clears the known Fiber callback association for one local.
    pub(crate) fn clear_fiber_start_sig(&mut self, name: &str) {
        self.fiber_start_sigs.remove(name);
    }

    /// Clears all compile-time callable associations after a control-flow join.
    ///
    /// This deliberately leaves mutation generations unchanged so an enclosing region can
    /// restore entry facts when no executable operation could have changed their local values.
    pub(crate) fn clear_static_callable_locals(&mut self) {
        self.static_callable_locals.clear();
        self.reflection_class_locals.clear();
        self.reflection_function_locals.clear();
        self.reflection_property_locals.clear();
        self.reflection_method_locals.clear();
        self.reflection_arg_array_locals.clear();
        self.fiber_start_sigs.clear();
    }

    /// Invalidates all compile-time callable associations after an unknown local mutation.
    ///
    /// Unlike a control-flow join, an eval or unresolved include can replace locals even when a
    /// preceding join already cleared their flow facts. Advance every tracked generation before
    /// clearing so an enclosing try region cannot restore an entry closure after the mutation.
    pub(crate) fn invalidate_static_callable_locals(&mut self) {
        for epoch in self.static_callable_local_epochs.values_mut() {
            *epoch = epoch.saturating_add(1);
        }
        self.clear_static_callable_locals();
    }

    /// Invalidates callable identity facts after an opaque opcode that can invoke PHP code.
    ///
    /// Statically resolved calls invalidate their known by-reference captures and arguments at
    /// their lowering sites. This fallback is reserved for invokers whose target cannot be
    /// recovered. Keeping known harmless calls out of it preserves unrelated closure identity.
    fn invalidate_callable_facts_after_user_code(
        &mut self,
        op: Op,
        operands: &[ValueId],
        immediate: Option<&Immediate>,
        effects: Effects,
    ) {
        let operand_types = operands
            .iter()
            .map(|operand| self.builder.value_php_type(*operand))
            .collect::<Vec<_>>();
        let local_type = match immediate {
            Some(Immediate::LocalSlot(slot)) => Some(self.builder.local_php_type(*slot)),
            _ => None,
        };
        // A collection safe point can re-enter PHP only through a destructor. Keep escaped
        // callable facts when the closed AOT class set has no destructor, so scalar container
        // cleanup does not erase a closure's explicit-scope specialization. Eval can add a
        // destructor at run time, so any preceding eval keeps the conservative boundary.
        let gc_can_invoke_user_code = op != Op::GcCollect
            || self.has_eval_barrier()
            || self.eval_executed()
            || self
                .classes
                .values()
                .any(|class| class.methods.contains_key("__destruct"));
        if gc_can_invoke_user_code
            && instruction_has_opaque_user_code_boundary(
            op,
            immediate,
            effects,
            &operand_types,
            local_type.as_ref(),
        )
        {
            self.invalidate_escaped_callable_locals();
        }
        let callback_indices = runtime_callback_operand_indices(op, immediate);
        if !callback_indices.is_empty() {
            // A builtin with two comparators invokes both: each one invalidates what it can reach.
            for callback_index in callback_indices {
                let binding = operands
                    .get(callback_index)
                    .and_then(|operand| self.static_callable_binding_for_operand(*operand));
                match binding {
                    Some(StaticCallableBinding::Closure { captures, .. }) => {
                        self.invalidate_callable_capture_locals(&captures);
                    }
                    Some(StaticCallableBinding::UserFunction(function)) => {
                        self.invalidate_callable_user_function(&function, None, &[]);
                    }
                    Some(
                        StaticCallableBinding::StaticMethod { .. }
                        | StaticCallableBinding::StaticMethodDescriptor { .. }
                        | StaticCallableBinding::InstanceMethod { .. },
                    ) => self.invalidate_escaped_callable_locals(),
                    Some(
                        StaticCallableBinding::ExternFunction(_)
                        | StaticCallableBinding::Builtin(_),
                    ) => {}
                    None => self.invalidate_escaped_callable_locals(),
                }
            }
            return;
        }
    }

    /// Invalidates every tracked callable local whose cell escaped this activation.
    fn invalidate_escaped_callable_locals(&mut self) {
        let escaped = escaped_callables::names(
            &self.static_callable_local_epochs,
            &self.ref_bound_locals,
            &self.all_global_var_names,
            self.in_main,
        );
        for name in escaped {
            self.clear_static_callable_local(&name);
        }
    }

    /// Invalidates callable locals whose cells can be reached through any PHP reference alias.
    fn invalidate_ref_bound_callable_locals(&mut self) {
        let names = self.ref_bound_locals.iter().cloned().collect::<Vec<_>>();
        for name in names {
            self.clear_static_callable_local(&name);
        }
    }

    /// Invalidates callable facts for caller locals passed to declared by-reference parameters.
    ///
    /// Argument normalization leaves regular operands in parameter order. Reference operands
    /// retain their original local-load marker, so this can identify exactly which caller cells
    /// the callee may write without discarding unrelated closure facts.
    pub(crate) fn invalidate_callable_ref_argument_locals(
        &mut self,
        signature: Option<&FunctionSig>,
        operands: &[ValueId],
    ) {
        let Some(signature) = signature else {
            return;
        };
        let names = operands
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                signature
                    .ref_params
                    .get(*index)
                    .copied()
                    .unwrap_or(false)
            })
            .filter_map(|(_, operand)| self.operand_local_name(*operand))
            .collect::<Vec<_>>();
        for name in names {
            self.clear_static_callable_local(&name);
        }
    }

    /// Invalidates caller cells directly writable by one statically resolved user function.
    pub(crate) fn invalidate_callable_user_function(
        &mut self,
        function: &str,
        signature: Option<&FunctionSig>,
        operands: &[ValueId],
    ) {
        self.invalidate_callable_ref_argument_locals(signature, operands);
        self.invalidate_ref_bound_callable_locals();
        // A declared by-reference container parameter lets the callee replace an element owned
        // by the caller. Releasing that element can run a destructor which writes program-global
        // callable storage, including through another statically resolved wrapper. The ordinary
        // global-name summary sees direct `global` declarations, but the destructor is reached
        // through the argument's contents rather than through a direct call edge.
        let ref_argument_cleanup_can_invoke_user_code = signature.is_some_and(|signature| {
            operands.iter().enumerate().any(|(index, operand)| {
                signature
                    .ref_params
                    .get(index)
                    .copied()
                    .unwrap_or(false)
                    && php_type_cleanup_may_invoke_user_code(
                        &self.builder.value_php_type(*operand),
                    )
            })
        });
        if ref_argument_cleanup_can_invoke_user_code {
            self.invalidate_escaped_callable_locals();
        }
        match self
            .function_global_names
            .get(&php_symbol_key(function.trim_start_matches('\\')))
            .cloned()
        {
            Some(Some(globals)) => {
                for name in globals {
                    self.clear_static_callable_local(&name);
                }
            }
            Some(None) | None => self.invalidate_top_level_global_callable_locals(),
        }
    }

    /// Invalidates callable facts backed by the top-level global storage namespace.
    fn invalidate_top_level_global_callable_locals(&mut self) {
        if !self.in_main {
            return;
        }
        let names = self
            .static_callable_local_epochs
            .keys()
            .filter(|name| self.all_global_var_names.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        for name in names {
            self.clear_static_callable_local(&name);
        }
    }

    /// Installs transitive direct-function global reachability for the top-level activation.
    pub(crate) fn set_function_global_names(
        &mut self,
        names: HashMap<String, Option<HashSet<String>>>,
    ) {
        self.function_global_names = names;
    }

    /// Invalidates exactly the caller locals exposed through one known closure's by-reference
    /// capture list. Direct static closure calls use this instead of treating every escaped local
    /// in the frame as reachable from that specific closure.
    pub(crate) fn invalidate_callable_capture_locals(&mut self, captures: &[ClosureCapture]) {
        self.invalidate_ref_bound_callable_locals();
        for name in captures
            .iter()
            .filter_map(|capture| capture.by_ref_local.as_deref())
        {
            self.clear_static_callable_local(name);
        }
    }

    /// Resolves a callable descriptor operand back to a tracked local binding when possible.
    fn static_callable_binding_for_operand(
        &self,
        operand: ValueId,
    ) -> Option<StaticCallableBinding> {
        let name = self.operand_local_name(operand)?;
        self.static_callable_local(&name)
    }

    /// Records callable identity for a compiler-owned callback temporary.
    pub(crate) fn bind_static_callable_temp(
        &mut self,
        name: &str,
        target: StaticCallableBinding,
    ) {
        let slot = self.local_slots.get(name).copied();
        if slot.is_some_and(|slot| self.builder.local_kind(slot) == LocalKind::HiddenTemp) {
            self.static_callable_local_epochs
                .entry(name.to_string())
                .or_default();
            self.static_callable_locals.insert(name.to_string(), target);
        }
    }

    /// Returns whether the named PHP variable should use program-global storage.
    ///
    /// Request superglobals (`$_SERVER`/`$_GET`/`$_POST`) route to the shared
    /// `_eir_global_*` symbol in EVERY scope — main and functions alike — so a
    /// function read targets the same storage the top-level `--web` prelude writes.
    fn uses_global_storage(&self, name: &str, kind: LocalKind) -> bool {
        kind == LocalKind::GlobalAlias
            || crate::superglobals::is_superglobal(name)
            || (self.in_main && self.all_global_var_names.contains(name))
    }

    /// Emits a store to the program-global symbol for a global alias variable.
    fn store_global_name(
        &mut self,
        name: &str,
        slot: LocalSlotId,
        value: LoweredValue,
        span: Option<Span>,
    ) {
        let data = self.intern_global_name(name);
        self.invalidate_callable_facts_after_user_code(
            Op::StoreGlobal,
            &[value.value],
            Some(&Immediate::GlobalName(data)),
            Op::StoreGlobal.default_effects(),
        );
        self.builder.emit_with_effects(
            Op::StoreGlobal,
            vec![value.value],
            Some(Immediate::GlobalName(data)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::StoreGlobal.default_effects(),
            span,
        );
        self.initialized_slots.insert(slot);
    }

    /// Stores one value into a program-global symbol without requiring a local alias slot.
    ///
    /// `$GLOBALS['name'] = $value` inside a function addresses program storage directly even
    /// when the frame also has an ordinary local named `$name`. The value is retained like a
    /// global-alias store, then the source temporary is released if this frame owned it.
    pub(crate) fn store_program_global(
        &mut self,
        name: &str,
        value: LoweredValue,
        span: Option<Span>,
    ) {
        let source = value;
        let source_is_owning = self.value_is_owning_temporary(value);
        let value = crate::ir_lower::ownership::acquire_if_refcounted(self, value, span);
        let data = self.intern_global_name(name);
        self.invalidate_callable_facts_after_user_code(
            Op::StoreGlobal,
            &[value.value],
            Some(&Immediate::GlobalName(data)),
            Op::StoreGlobal.default_effects(),
        );
        self.builder.emit_with_effects(
            Op::StoreGlobal,
            vec![value.value],
            Some(Immediate::GlobalName(data)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::StoreGlobal.default_effects(),
            span,
        );
        if source_is_owning {
            crate::ir_lower::ownership::release_if_owned(self, source, span);
        }
    }

    /// Returns whether `name` addresses program-global storage rather than a frame local or a
    /// superglobal projection. Superglobals keep the existing `$GLOBALS` projection path because
    /// their storage is populated outside `StoreGlobal`.
    pub(crate) fn has_program_global_storage(&self, name: &str) -> bool {
        !crate::superglobals::is_superglobal(name)
            && (self.local_uses_global_storage(name)
                || self.global_write_names.contains(name)
                || self.all_global_var_names.contains(name)
                || self.top_level_env.contains_key(name))
    }

    /// Reads a program global's written marker as a PHP `bool`.
    pub(crate) fn global_written(&mut self, name: &str, span: Span) -> LoweredValue {
        let data = self.intern_global_name(name);
        self.emit_value(
            Op::GlobalWritten,
            Vec::new(),
            Some(Immediate::GlobalName(data)),
            PhpType::Bool,
            Op::GlobalWritten.default_effects(),
            Some(span),
        )
    }

    /// Marks a program global as defined without replacing its value.
    pub(crate) fn mark_global_written(&mut self, name: &str, span: Option<Span>) {
        let data = self.intern_global_name(name);
        self.emit_void(
            Op::MarkGlobalWritten,
            Vec::new(),
            Some(Immediate::GlobalName(data)),
            Op::MarkGlobalWritten.default_effects(),
            span,
        );
    }

    /// Clears a program global's written marker after `unset` removes the binding.    /// Clears a program global's written marker after `unset` removes the binding.
    pub(crate) fn clear_global_written(&mut self, name: &str, span: Option<Span>) {
        let data = self.intern_global_name(name);
        self.emit_void(
            Op::ClearGlobalWritten,
            Vec::new(),
            Some(Immediate::GlobalName(data)),
            Op::ClearGlobalWritten.default_effects(),
            span,
        );
    }

    /// Drops a program global's share of its reference set before `unset` stores null in it.
    pub(crate) fn detach_global_reference(&mut self, name: &str, span: Option<Span>) {
        let data = self.intern_global_name(name);
        self.emit_void(
            Op::DetachGlobalReference,
            Vec::new(),
            Some(Immediate::GlobalName(data)),
            Op::DetachGlobalReference.default_effects(),
            span,
        );
    }

    /// Creates a hidden reference variable that shares the storage of a program global.
    ///
    /// The value of a program global lives in its symbol, never in the frame slot declared
    /// under the same name, so binding or promoting `name` itself would leave the global out
    /// of the new reference set. The alias owns a managed cell holding a share of the global's
    /// persistent wrapper; the caller retires it with `release_ref_cell_owner`. Returns `None`
    /// for a name without boxed global storage.
    pub(crate) fn stage_global_reference_alias(
        &mut self, name: &str, span: Option<Span>,
    ) -> Option<String> {
        if !self.local_uses_global_storage(name)
            || self.extern_global_type(name).is_some()
            || self.should_load_from_eval_scope(name)
            || self.global_alias_type(name) != PhpType::Mixed
        {
            return None;
        }
        // PHP creates an undefined variable when a reference binds it, so later reads of the name
        // must not take the undefined-variable path.
        self.declare_local(name, PhpType::Mixed);
        let (alias, _owner) = self.predeclare_returned_ref_cell_staging();
        let global = self.intern_global_name(name);
        let address = self.emit_value(
            Op::LoadGlobalRefCell, Vec::new(), Some(Immediate::GlobalName(global)),
            PhpType::Pointer(None), Op::LoadGlobalRefCell.default_effects(), span,
        );
        let cell = self.emit_value(
            Op::RuntimeCall, vec![address.value],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ReferenceCellShareStorage)),
            PhpType::Pointer(None), crate::ir_lower::effects_lookup::runtime_effects(), span,
        );
        self.adopt_returned_ref_cell_into(&alias, cell, PhpType::Mixed, span);
        Some(alias)
    }

    /// Reads a program-global symbol as a PHP `mixed` value.
    pub(crate) fn load_program_global(&mut self, name: &str, span: Span) -> LoweredValue {
        let data = self.intern_global_name(name);
        self.emit_value(
            Op::LoadGlobal,
            Vec::new(),
            Some(Immediate::GlobalName(data)),
            PhpType::Mixed,
            Op::LoadGlobal.default_effects(),
            Some(span),
        )
    }

    /// Emits a store opcode to an already declared local or static-local slot.
    fn store_slot_with_op(
        &mut self,
        slot: LocalSlotId,
        value: LoweredValue,
        op: Op,
        span: Option<Span>,
    ) {
        self.invalidate_callable_facts_after_user_code(
            op,
            &[value.value],
            Some(&Immediate::LocalSlot(slot)),
            op.default_effects(),
        );
        self.builder.emit_with_effects(
            op,
            vec![value.value],
            Some(Immediate::LocalSlot(slot)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            op.default_effects(),
            span,
        );
        if op == Op::StoreLocal && self.builder.local_kind(slot) == LocalKind::PhpLocal {
            self.assigned_php_local_slots.insert(slot);
        }
        self.initialized_slots.insert(slot);
    }

    /// Keeps the original RHS and assignment-site mode beside the alias's physical target type.
    fn store_ref_cell_slot(
        &mut self,
        slot: LocalSlotId,
        value: LoweredValue,
        alias_ty: PhpType,
        source_owner: Option<LocalSlotId>,
        span: Option<Span>,
    ) {
        let strict_types = self.builder.emit_const_bool(crate::source::current_strict_types());
        let mut operands = vec![value.value, strict_types];
        if let Some(owner) = source_owner {
            let php_type = self.builder.local_php_type(owner);
            let load = self.builder.emit_with_effects(
                Op::LoadLocal, Vec::new(), Some(Immediate::LocalSlot(owner)),
                value_ir_type(&php_type), php_type, Ownership::Borrowed,
                Op::LoadLocal.default_effects(), span,
            ).expect("reference source owner is an addressable parking slot");
            operands.push(load);
        }
        self.invalidate_callable_facts_after_user_code(
            Op::StoreRefCell,
            &[value.value],
            Some(&Immediate::LocalSlot(slot)),
            Op::StoreRefCell.default_effects(),
        );
        self.builder.emit_with_effects(
            Op::StoreRefCell,
            operands,
            Some(Immediate::LocalSlot(slot)),
            IrType::Void,
            alias_ty,
            Ownership::NonHeap,
            Op::StoreRefCell.default_effects(),
            span,
        );
        self.initialized_slots.insert(slot);
    }

    /// Starts a call-local capture group without disturbing a surrounding argument evaluation.
    pub(crate) fn begin_argument_guard_scope(&mut self) {
        self.argument_guard_scopes.push(Vec::new());
    }

    /// Finishes capture registration while keeping emitted guards active through invocation.
    pub(crate) fn end_argument_guard_scope(&mut self) {
        self.argument_guard_scopes.pop().expect("balanced argument capture scope");
    }

    /// Guards provisional owning local views without consuming a live variable's reference.
    /// Finalization removes these guards when the final slot lends the payload instead.
    pub(crate) fn guard_owned_local_views(&mut self, values: &[LoweredValue], span: Span) -> Vec<ValueId> {
        let mut guarded = Vec::new();
        self.begin_argument_guard_scope();
        for (index, value) in values.iter().enumerate() {
            if self.value_is_owned_unboxed_local_load(value.value)
                && !self.has_call_argument_guard(value.value)
            {
                self.guard_call_argument(*value, index, span);
                guarded.push(value.value);
            }
        }
        self.end_argument_guard_scope();
        guarded
    }

    /// Protects a captured argument in PHP parameter order until normal release or unwinding.
    pub(crate) fn guard_call_argument(&mut self, value: LoweredValue, parameter: usize, span: Span) {
        let ty = self.builder.value_php_type(value.value);
        if !Ownership::php_type_needs_lifetime_tracking(&ty) { return; }
        let previous = self.argument_guard_scopes.last().expect("active call capture scope")
            .iter().filter(|(index, _)| *index < parameter).max_by_key(|(index, _)| *index)
            .map(|(_, token)| *token);
        let anchor = previous.unwrap_or_else(|| self.builder.emit_const_i64(0));
        let token = self.emit_value(Op::RuntimeCall, vec![value.value, anchor],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ExceptionGuardOwned)),
            PhpType::Int, Effects::WRITES_GLOBAL, Some(span));
        self.argument_guards.insert(value.value, token.value);
        self.argument_guard_scopes.last_mut().expect("active call capture scope").push((parameter, token.value));
    }

    /// Reports whether construction already registered exceptional ownership for this call operand.
    pub(crate) fn has_call_argument_guard(&self, value: ValueId) -> bool {
        self.argument_guards.contains_key(&value)
    }

    /// Lists an operand's existing guard as parameter `parameter` of the current capture group,
    /// so a guard the group registers later for a later parameter goes after it in unwind order.
    /// An operand without a guard lists nothing.
    pub(crate) fn order_after_call_argument_guard(&mut self, value: ValueId, parameter: usize) {
        if let Some(&token) = self.argument_guards.get(&value) {
            self.argument_guard_scopes.last_mut().expect("active call capture scope").push((parameter, token));
        }
    }


    /// Refreshes an active indexed or associative argument guard after mutation can replace its heap address.
    pub(crate) fn refresh_argument_array_guard(&mut self, array: LoweredValue, span: Span) {
        let Some(&token) = self.argument_guards.get(&array.value) else { return; };
        let target = if matches!(self.builder.value_php_type(array.value), PhpType::AssocArray { .. }) {
            crate::ir::RuntimeCallTarget::ExceptionUpdateHashGuard
        } else { crate::ir::RuntimeCallTarget::ExceptionUpdateArrayGuard };
        self.emit_void(Op::RuntimeCall, vec![array.value, token],
            Some(Immediate::RuntimeCall(target)),
            Effects::WRITES_GLOBAL, Some(span));
    }

    /// Ends exceptional ownership immediately before normal call cleanup consumes a captured value.
    pub(crate) fn unguard_call_argument(&mut self, value: ValueId, span: Span) {
        if let Some(token) = self.argument_guards.remove(&value) {
            self.emit_void(Op::RuntimeCall, vec![token],
                Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ExceptionUnguardOwned)),
                Effects::WRITES_GLOBAL, Some(span));
        }
    }

    /// Emits a void opcode with optional operands and source span.
    pub(crate) fn emit_void(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        effects: Effects,
        span: Option<Span>,
    ) {
        self.invalidate_callable_facts_after_user_code(op, &operands, immediate.as_ref(), effects);
        self.builder.emit_with_effects(
            op,
            operands,
            immediate,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            effects,
            span,
        );
    }

    /// Boxes a value into a Mixed cell and releases the producer's reference when the
    /// operand is an owning temporary. `__rt_mixed_from_value` retains refcounted payloads
    /// (objects, arrays, hashes, callables, nested cells) and persists strings, so the
    /// boxed cell always carries its own reference or copy; keeping the producer's
    /// reference too leaked one payload per boxing (issue #484). Borrowed operands (e.g.
    /// a loaded local) are left untouched — the box's retain is their +1.
    pub(crate) fn box_value_as_mixed(
        &mut self,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let release_source = self.value_is_owning_temporary(value);
        // Boxing an existing cell is only a pointer move. Create a distinct owner
        // before releasing a temporary source or lending a borrowed caller's cell.
        let source = self.builder.value_php_type(value.value).codegen_repr();
        let op = if matches!(source, PhpType::Mixed | PhpType::Union(_)) {
            Op::MixedClone
        } else { Op::MixedBox };
        let boxed = self.emit_value(
            op,
            vec![value.value],
            None,
            php_type,
            op.default_effects(),
            span,
        );
        if release_source {
            crate::ir_lower::ownership::release_if_owned(self, value, span);
        }
        boxed
    }

    /// Widens a pointer array or hash to boxed Mixed elements, leaving any other value as it is.
    ///
    /// Each null pointer word becomes PHP null and each live word its integer address, so a view
    /// of the container through `mixed` agrees with its `?ptr<T>` element reads. A borrowed
    /// source is copied first, so the pointer container itself keeps its storage.
    pub(crate) fn widen_pointer_container_to_mixed(
        &mut self,
        value: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let source_ty = self.builder.value_php_type(value.value).codegen_repr();
        let target_ty = match &source_ty {
            PhpType::Array(elem) if matches!(elem.codegen_repr(), PhpType::Pointer(_)) => {
                PhpType::Array(Box::new(PhpType::Mixed))
            }
            PhpType::AssocArray { key, value: elem }
                if matches!(elem.codegen_repr(), PhpType::Pointer(_)) =>
            {
                PhpType::AssocArray {
                    key: key.clone(),
                    value: Box::new(PhpType::Mixed),
                }
            }
            _ => return value,
        };
        crate::ir_lower::expr::coerce_container_to_mixed_payload(
            self,
            value,
            &source_ty,
            &target_ty,
            span.unwrap_or_else(Span::dummy),
        )
    }

    /// Emits a value-producing opcode with computed storage and ownership metadata.
    pub(crate) fn emit_value(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> LoweredValue {
        let ir_type = value_ir_type(&php_type);
        let ownership = Ownership::for_php_type(&php_type);
        self.invalidate_callable_facts_after_user_code(op, &operands, immediate.as_ref(), effects);
        let value = self
            .builder
            .emit_with_effects(
                op, operands, immediate, ir_type, php_type, ownership, effects, span,
            )
            .expect("value opcode produces a value");
        LoweredValue { value, ir_type }
    }

    /// Retypes a packed record address only when a pointer sink consumes it.
    ///
    /// Packed producers keep their record-shaped metadata so field-access optimization still
    /// recognizes them and does not insert pointer null checks. `Move` is the existing pure
    /// forwarding operation, so this changes only the sink-facing PHP and EIR types while
    /// preserving the raw address payload. The sink's pointer type wins even when it names
    /// another class: the checker accepts any pointer for any pointer, and the payload is the
    /// same address either way.
    ///
    /// A PHP `null` reaching a pointer sink (including a `?ptr<T>` slot, stored as one pointer
    /// word) becomes the word 0: null and a null pointer are the same value there, and the
    /// ordinary null sentinel word would read as a live address.
    pub(crate) fn retype_packed_address_for_pointer_sink(
        &mut self,
        value: LoweredValue,
        expected: &PhpType,
        span: Option<Span>,
    ) -> LoweredValue {
        let source = self.builder.value_php_type(value.value).codegen_repr();
        let PhpType::Pointer(target) = expected.codegen_repr() else {
            return value;
        };
        if matches!(source, PhpType::Void | PhpType::Never) {
            return self.emit_value(
                Op::ConstI64,
                Vec::new(),
                Some(Immediate::I64(0)),
                PhpType::Pointer(target),
                Op::ConstI64.default_effects(),
                span,
            );
        }
        if !matches!(source, PhpType::Packed(_)) {
            return value;
        }
        self.emit_value(
            Op::Move,
            vec![value.value],
            None,
            PhpType::Pointer(target),
            Op::Move.default_effects(),
            span,
        )
    }

    /// Retypes a value written into an array or hash element for pointer storage.
    ///
    /// A packed record address is stored as the `ptr<T>` word the checker types it as, whatever
    /// the container's current element type: an empty local array takes its element type from
    /// the first write, and a `Packed` value there would widen it to boxed `mixed`. `null`
    /// becomes the word 0 only when the container already stores pointers; anywhere else it
    /// stays PHP null.
    pub(crate) fn retype_value_for_container_element(
        &mut self,
        container_ty: &PhpType,
        value: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let element = match container_ty.codegen_repr() {
            PhpType::Array(element) => Some(*element),
            PhpType::AssocArray { value, .. } => Some(*value),
            _ => None,
        };
        if let Some(element) =
            element.filter(|element| matches!(element.codegen_repr(), PhpType::Pointer(_)))
        {
            return self.retype_packed_address_for_pointer_sink(value, &element, span);
        }
        match self.builder.value_php_type(value.value).codegen_repr() {
            PhpType::Packed(class_name) => self.retype_packed_address_for_pointer_sink(
                value,
                &PhpType::Pointer(Some(class_name)),
                span,
            ),
            _ => value,
        }
    }

    /// Emits a value-producing opcode whose result is an unconditional owned reference.
    ///
    /// This is reserved for runtime transfers such as `CatchBind`, where the opcode clears
    /// the source runtime cell and hands its sole reference to the returned SSA value.
    pub(crate) fn emit_owned_value(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> LoweredValue {
        let ir_type = value_ir_type(&php_type);
        self.invalidate_callable_facts_after_user_code(op, &operands, immediate.as_ref(), effects);
        let value = self
            .builder
            .emit_with_effects(
                op,
                operands,
                immediate,
                ir_type,
                php_type,
                Ownership::Owned,
                effects,
                span,
            )
            .expect("owned value opcode produces a value");
        LoweredValue { value, ir_type }
    }

    /// Emits an `is_truthy` conversion unless the value is an integer that is already its own
    /// truthiness.
    ///
    /// A raw PHP null is also an I64 (the null literal or an assignment expression whose
    /// right-hand side is null), and its sentinel is nonzero, so a `Void`/`Never` value must
    /// still go through `is_truthy`, whose null arm answers false (#1990).
    pub(crate) fn truthy(&mut self, input: LoweredValue, span: Option<Span>) -> LoweredValue {
        if let Some(value) = super::expr::object_operators::lower_object_truthy(self, input, span) {
            return value;
        }
        if input.ir_type == IrType::I64
            && !matches!(
                self.builder.value_php_type(input.value).codegen_repr(),
                PhpType::Void | PhpType::Never
            )
        {
            return input;
        }
        self.emit_value(
            Op::IsTruthy,
            vec![input.value],
            None,
            PhpType::Bool,
            Op::IsTruthy.default_effects(),
            span,
        )
    }

    /// Computes truthiness and releases `input` when this path owns it.
    ///
    /// `IsTruthy` reads its operand and yields a fresh, non-aliasing boolean, so
    /// a branch condition that consumes an owned temporary — e.g. the boxed
    /// `Mixed` result of `$x[0] ?? default` fed into an `if`/ternary/`&&`/`!` —
    /// must release that temporary here or it leaks on the truthiness path
    /// (issue #586). Use this at condition sites that discard the original
    /// value; callers that also forward it (short ternary `?:`) must keep using
    /// [`Self::truthy`], which never releases.
    pub(crate) fn truthy_consuming(
        &mut self,
        input: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let owns_input = self.value_is_owning_temporary(input);
        // A first-class callable is an owned Closure object held as an `I64` pointer, so `truthy`
        // would hand it back as its own condition and nothing could release it after the
        // branch. A Closure is always truthy: materialize that constant and release the
        // temporary (and the receiver it captured) here.
        if owns_input
            && self
                .builder
                .value_defining_instruction(input.value)
                .is_some_and(|inst| inst.op == Op::FirstClassCallableNew)
        {
            let result = super::expr::emit_bool_literal(self, true, span);
            crate::ir_lower::ownership::release_if_owned(self, input, span);
            return result;
        }
        let result = self.truthy(input, span);
        // Only release when a distinct boolean was produced; the `I64` fast path
        // in `truthy` returns `input` itself (and non-heap values never own).
        if owns_input && result.value != input.value {
            crate::ir_lower::ownership::release_if_owned(self, input, span);
        }
        result
    }
}

impl crate::builtins::semantics::BuiltinLoweringContext for LoweringContext<'_, '_> {
    /// Returns the source file associated with the enclosing lowered function.
    fn source_path(&self) -> Option<&str> {
        self.source_path.as_deref()
    }

    /// Reads the profile-resolved `E_ALL` literal installed during compiler prescan.
    fn error_reporting_mask(&self) -> i64 {
        self.constants
            .get("E_ALL")
            .and_then(|(value, _)| match value {
                ExprKind::IntLiteral(mask) => Some(*mask),
                _ => None,
            })
            .unwrap_or_else(|| {
                crate::php_version::PhpVersion::default().error_reporting_mask()
            })
    }

    /// Reads the profile-resolved `PHP_VERSION_ID` literal installed during compiler prescan.
    fn php_version_id(&self) -> i64 {
        self.constants
            .get("PHP_VERSION_ID")
            .and_then(|(value, _)| match value {
                ExprKind::IntLiteral(id) => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| i64::from(crate::php_version::PhpVersion::default().version_id()))
    }

    /// Reads the literal text of a `ConstStr` operand from the module data pool.
    fn string_literal(&self, value: ValueId) -> Option<String> {
        let inst = self.builder.value_defining_instruction(value)?;
        let (Op::ConstStr, Some(Immediate::Data(data))) = (inst.op, inst.immediate.as_ref()) else {
            return None;
        };
        self.data.strings.get(data.as_raw() as usize).cloned()
    }

    /// Records that a forwarded string value owns nothing of its own.
    fn mark_value_borrowed(&mut self, value: ValueId) {
        self.builder.set_value_ownership(value, Ownership::Borrowed);
    }

    /// Loads each PHP-visible parameter through its current name binding.
    fn current_frame_arguments(&mut self, span: Span) -> Vec<ValueId> {
        let names = self
            .builder
            .function()
            .signature
            .as_ref()
            .map(|signature| {
                signature
                    .params
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        names
            .into_iter()
            .map(|name| self.load_local(&name, Some(span)).value)
            .collect()
    }

    /// Returns PHP metadata already attached to an EIR operand.
    fn value_php_type(&self, value: ValueId) -> PhpType {
        self.builder.value_php_type(value)
    }

    /// Reads a constant integer operand so builtins can select a compile-time shape.
    fn constant_i64(&self, value: ValueId) -> Option<i64> {
        let instruction = self.builder.value_defining_instruction(value)?;
        match (instruction.op, &instruction.immediate) {
            (crate::ir::Op::ConstI64, Some(crate::ir::Immediate::I64(value))) => Some(*value),
            _ => None,
        }
    }

    /// Reports whether one of the program's declared classes is the named internal class.
    fn has_class(&self, name: &str) -> bool {
        self.classes
            .keys()
            .any(|class| class.eq_ignore_ascii_case(name))
    }

    /// Reports whether the compiled program declares the named userland function.
    fn has_function(&self, name: &str) -> bool {
        self.functions
            .keys()
            .any(|declared| declared.eq_ignore_ascii_case(name))
    }

    /// Interns a class-name literal through the module data pool.
    fn intern_class_name(&mut self, value: &str) -> DataId {
        LoweringContext::intern_class_name(self, value)
    }

    /// Interns an ordinary string through the module data pool.
    fn intern_string(&mut self, value: &str) -> DataId {
        LoweringContext::intern_string(self, value)
    }

    /// Emits a backend-neutral builtin operation through the ordinary EIR builder path.
    fn emit_value(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let lowered = LoweringContext::emit_value(
            self,
            op,
            operands,
            immediate,
            php_type,
            effects,
            span,
        );
        crate::builtins::semantics::LoweredBuiltinValue {
            value: lowered.value,
        }
    }

    /// Emits a void backend-neutral builtin operation through the ordinary EIR builder path.
    fn emit_void(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        effects: Effects,
        span: Option<Span>,
    ) {
        LoweringContext::emit_void(self, op, operands, immediate, effects, span);
    }

    /// Emits a typed runtime call whose helper symbol and physical ABI remain backend-owned.
    fn emit_runtime_call(
        &mut self,
        target: crate::ir::RuntimeCallTarget,
        operands: Vec<ValueId>,
        php_type: PhpType,
        effects: Effects,
        span: Option<Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let target = match target {
            crate::ir::RuntimeCallTarget::Function(target)
                if matches!(
                    target,
                    crate::ir::RuntimeFnId::FunctionExists
                        | crate::ir::RuntimeFnId::IsCallable
                        | crate::ir::RuntimeFnId::ObStart
                        | crate::ir::RuntimeFnId::StripTags
                        | crate::ir::RuntimeFnId::SetTimeLimit
                        | crate::ir::RuntimeFnId::Getrusage
                        | crate::ir::RuntimeFnId::TimeNanosleep
                        | crate::ir::RuntimeFnId::TimeSleepUntil
                        | crate::ir::RuntimeFnId::Chroot
                        | crate::ir::RuntimeFnId::CliSetProcessTitle
                        | crate::ir::RuntimeFnId::ParseIniString
                        | crate::ir::RuntimeFnId::ParseIniFile
                        | crate::ir::RuntimeFnId::HighlightString
                        | crate::ir::RuntimeFnId::HighlightFile
                        | crate::ir::RuntimeFnId::ShowSource
                        | crate::ir::RuntimeFnId::PhpStripWhitespace
                        | crate::ir::RuntimeFnId::Assert
                        | crate::ir::RuntimeFnId::AssertOptions
                        | crate::ir::RuntimeFnId::Implode
                        | crate::ir::RuntimeFnId::Join
                ) || target.string_callback_operand_index().is_some()
                    || target.uses_mbstring_runtime() =>
            {
                crate::ir::RuntimeCallTarget::ProfiledFunction {
                    target,
                    arguments: crate::ir::RuntimeArgumentLayout::Values,
                    strict_php: crate::strict_php::is_enabled(),
                    strict_types: Some(crate::source::current_strict_types()),
                }
            }
            target => target,
        };
        let lowered = LoweringContext::emit_value(
            self,
            Op::RuntimeCall,
            operands,
            Some(Immediate::RuntimeCall(target)),
            php_type,
            effects,
            span,
        );
        crate::builtins::semantics::LoweredBuiltinValue {
            value: lowered.value,
        }
    }

    /// Emits a direct `Op::Call` to a declared PHP function through the ordinary user-call
    /// path, with the conservative user-call effect set.
    ///
    /// A prelude helper called from a builtin's `Eir` lowering never goes through the ordinary
    /// call-argument planner, so this boundary must append the ABI-only
    /// `crate::func_args` slots itself. They only exist when `eval()` is reachable
    /// (`capture_all_frames`) and the helper does not inspect them; an empty collector keeps
    /// the callee ABI complete without changing PHP-visible arguments.
    fn emit_user_call(
        &mut self,
        name: &str,
        mut operands: Vec<ValueId>,
        php_type: PhpType,
        span: Option<Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let signature = self.functions.get(name).cloned();
        let at = span.unwrap_or_else(Span::dummy);
        let expression = Expr::new(ExprKind::Null, at);
        let actual_count = operands.len();
        let extra = crate::ir_lower::expr::object_operators::append_hidden_arguments(
            self, signature.as_ref(), &mut operands, actual_count, &expression,
        );
        let data = self.intern_function_name(name);
        let effects = crate::ir_lower::effects_lookup::user_call_effects(name);
        // A prelude helper can box operands and then throw before its post-call releases.
        // Park each owned temporary in the unwind chain for the call's duration so a caught
        // helper exception retires it exactly once.
        // Only the GMP prelude boxes its own operands inside the lowering hook; those boxes
        // are the ones the unwind chain must own. Other prelude helpers pass caller storage
        // through unchanged, and pinning an acquired local would release the caller's object.
        let pins = if name.starts_with("__elephc_gmp_")
            && effects.contains(crate::ir::Effects::MAY_THROW)
        {
            crate::ir_lower::expr::call_operand_owners::pin_in_flight_owners(
                self,
                &operands,
                span.unwrap_or_else(crate::span::Span::dummy),
            )
        } else {
            let hidden = extra.iter().map(|value| value.value).collect::<Vec<_>>();
            crate::ir_lower::expr::pin_in_flight_owners(self, &hidden, at)
        };
        let lowered = LoweringContext::emit_value(
            self,
            Op::Call,
            operands,
            Some(Immediate::Data(data)),
            php_type,
            effects,
            span,
        );
        crate::ir_lower::expr::unpin_in_flight_owners(self, pins, at);
        for value in extra { crate::ir_lower::ownership::release_if_owned(self, value, Some(at)); }
        crate::builtins::semantics::LoweredBuiltinValue {
            value: lowered.value,
        }
    }

    /// Pins only the lowering-owned temporaries in `owned`, never a borrowed caller operand,
    /// so the unwind chain owns exactly the references the normal path releases below.
    fn emit_user_call_owning(
        &mut self,
        name: &str,
        operands: Vec<ValueId>,
        owned: &[ValueId],
        php_type: PhpType,
        span: Option<Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let at = span.unwrap_or_else(Span::dummy);
        let pins = crate::ir_lower::expr::call_operand_owners::pin_in_flight_owners(self, owned, at);
        let lowered = crate::builtins::semantics::BuiltinLoweringContext::emit_user_call(
            self, name, operands, php_type, span,
        );
        crate::ir_lower::expr::unpin_in_flight_owners(self, pins, at);
        for value in owned {
            LoweringContext::emit_void(self, Op::Release, vec![*value], None, Op::Release.default_effects(), span);
        }
        lowered
    }

    /// Resolves the operand back to the variable it was loaded from and stores through
    /// `store_local`, which routes by storage kind (frame slot, `static`, `global`,
    /// reference cell, extern global, eval scope), so the variable is (re)declared at the
    /// output type and the previous occupant is released exactly like a source-level
    /// assignment.
    fn store_operand_local(
        &mut self,
        operand: ValueId,
        value: ValueId,
        php_type: PhpType,
        span: Option<Span>,
    ) -> bool {
        let Some(name) = self.operand_local_name(operand) else {
            return false;
        };
        let lowered = LoweredValue {
            value,
            ir_type: value_ir_type(&php_type),
        };
        self.store_local(&name, lowered, php_type, span);
        true
    }
}

impl LoweringContext<'_, '_> {
    /// Returns the statically-decided throw site for `span` in the body currently lowered.
    ///
    /// The checker records each site with the scope that resolved it, because a trait body
    /// is checked once per using class; looking the entry up by span alone would apply the
    /// last class's decision to every class sharing that body.
    pub(crate) fn throw_access_site(&self, span: Span) -> Option<&ThrowAccessInfo> {
        self.throw_access_sites
            .get(&(self.loop_storage_scope.clone(), span))
    }

    /// Returns the PHP variable an operand was loaded from, for every load shape
    /// `load_local` emits, or `None` for any other value (a literal, a call result, a
    /// property read).
    ///
    /// Frame, `static` and reference-cell loads carry their `LocalSlot`, which maps back
    /// to the name through `local_slots`; `global`, extern-global and eval-scope loads
    /// carry the interned `GlobalName`, which maps back through the module data pool.
    fn operand_local_name(&self, operand: ValueId) -> Option<String> {
        let inst = self.builder.value_defining_instruction(operand)?;
        match (inst.op, &inst.immediate) {
            (
                Op::LoadLocal | Op::LoadStaticLocal | Op::LoadRefCell | Op::LoadRefCellValue,
                Some(Immediate::LocalSlot(slot)),
            ) => self
                .local_slots
                .iter()
                .find(|(_, candidate)| *candidate == slot)
                .map(|(name, _)| name.clone()),
            (
                Op::LoadGlobal | Op::ExternGlobalLoad | Op::EvalScopeGet,
                Some(Immediate::GlobalName(data)),
            ) => self.data.global_names.get(data.as_raw() as usize).cloned(),
            _ => None,
        }
    }
}

/// Returns whether an abandoned slot still needs `ZeroLocalSlot` after its occupant's release.
///
/// The zero exists for the frame epilogue, which cleans every slot whose storage type is
/// refcounted, the abandoned one included. Two numeric storage shapes do not need it:
/// - raw `int`, `float` and `bool` storage, which no cleanup path ever releases; and
/// - a boxed `mixed` slot whose occupant `release_local_slot` has just retired
///   (`released_store_owner`, which also requires an ordinary store to own the slot), because
///   that retirement stores zero over the slot before it drops the reference, on every target,
///   for heap cells and numeric frame cells alike.
///
/// Every other storage keeps the zero it always had, including a `mixed` slot nothing released.
fn abandoned_slot_needs_zeroing(storage: &PhpType, released_store_owner: bool) -> bool {
    match storage.codegen_repr() {
        PhpType::Int | PhpType::Float | PhpType::Bool => false,
        PhpType::Mixed => !released_store_owner,
        _ => true,
    }
}

/// Returns true for addressable local kinds whose `StoreLocal` overwrites owned storage.
fn local_kind_uses_plain_store_cleanup(kind: LocalKind) -> bool {
    matches!(
        kind,
        LocalKind::PhpLocal
            | LocalKind::HiddenTemp
            | LocalKind::OwnedTemp
            | LocalKind::NamedArgTemp
    )
}

/// Returns the callback operand used by a runtime helper that invokes PHP code.
pub(super) fn runtime_callback_operand_index(op: Op, immediate: Option<&Immediate>) -> Option<usize> {
    let (
        Op::RuntimeCall,
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(target)
            | crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. },
        )),
    ) = (op, immediate)
    else {
        return None;
    };
    target.string_callback_operand_index()
}

/// Returns every callback operand of a runtime helper that invokes PHP code, in call order:
/// one for most helpers, two for a set operation with a value and a key comparator.
fn runtime_callback_operand_indices(op: Op, immediate: Option<&Immediate>) -> Vec<usize> {
    let (
        Op::RuntimeCall,
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(target)
            | crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. },
        )),
    ) = (op, immediate)
    else {
        return Vec::new();
    };
    target.string_callback_operand_indices().collect()
}

/// Returns whether one emitted operation invokes PHP through an unresolved target.
pub(super) fn opcode_has_opaque_user_code_target(op: Op, immediate: Option<&Immediate>) -> bool {
    if matches!(
        op,
        Op::FunctionVariantCall
            | Op::ClosureCall
            | Op::CallableDescriptorInvoke
            | Op::ExprCall
            | Op::PipeCall
            | Op::MethodCall
            | Op::NullsafeMethodCall
            | Op::StaticMethodCall
            | Op::EvalStaticMethodCall
            | Op::EvalLiteralCall
            | Op::EvalFunctionCall
            | Op::EvalFunctionCallArray
            | Op::ObjectNew
            | Op::EvalObjectNew
            | Op::IteratorMethodCall
            | Op::IterStart
            | Op::IterCurrentKey
            | Op::IterCurrentValue
            | Op::IterNext
            | Op::SplRuntimeCall
            | Op::FiberRuntimeCall
            | Op::DynamicObjectNew
            | Op::DynamicObjectNewMixed
            | Op::DynamicPdoStatementConstructorCall
            | Op::MixedArrayGetForWrite
            | Op::GeneratorYield
            | Op::GeneratorYieldFrom
            | Op::PropGet
            | Op::PropGetForWrite
            | Op::PropSet
            | Op::PropUnset
            | Op::DynamicPropGet
            | Op::DynamicPropSet
            | Op::DynamicPropUnset
            | Op::NullsafePropGet
            | Op::GcCollect
            | Op::Warn
    ) {
        return true;
    }
    match (op, immediate) {
        (Op::RuntimeCall, Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::PositionalImplode))) => true,
        (
            Op::RuntimeCall,
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::Function(target)
                | crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. },
            )),
        ) => {
            matches!(
                target,
                crate::ir::RuntimeFnId::CloneWith
                    | crate::ir::RuntimeFnId::CurlEasyPerform
                    | crate::ir::RuntimeFnId::CurlMultiExec
                    | crate::ir::RuntimeFnId::Serialize
                    | crate::ir::RuntimeFnId::Unserialize
                    | crate::ir::RuntimeFnId::Implode
                    | crate::ir::RuntimeFnId::Join
                    | crate::ir::RuntimeFnId::ArrayFlip
                    | crate::ir::RuntimeFnId::ArraySum
                    | crate::ir::RuntimeFnId::ArrayProduct
                    | crate::ir::RuntimeFnId::ObClean
                    | crate::ir::RuntimeFnId::ObEndClean
                    | crate::ir::RuntimeFnId::ObEndFlush
                    | crate::ir::RuntimeFnId::ObFlush
                    | crate::ir::RuntimeFnId::ObGetClean
                    | crate::ir::RuntimeFnId::ObGetFlush
            )
        }
        (
            Op::RuntimeCall,
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Pcntl(
                crate::ir::PcntlRuntime::SignalDispatch,
            ))),
        ) => true,
        (Op::CoreBuiltin, Some(Immediate::I64(selector))) => {
            matches!(crate::ir::CoreBuiltinOp::from_i64(*selector),
                Some(crate::ir::CoreBuiltinOp::TriggerError | crate::ir::CoreBuiltinOp::BuiltinNotice | crate::ir::CoreBuiltinOp::BuiltinWarning | crate::ir::CoreBuiltinOp::BuiltinWarningAt | crate::ir::CoreBuiltinOp::BuiltinDeprecatedAt | crate::ir::CoreBuiltinOp::BuiltinDeprecated))
        }
        _ => false,
    }
}

/// Returns whether releasing a value of this storage type can reach a user destructor.
pub(super) fn php_type_cleanup_may_invoke_user_code(php_type: &PhpType) -> bool {
    // A union is asked member by member BEFORE its representation is consulted: `?string`
    // collapses to `Mixed` storage, but releasing a string-or-null slot can never reach a
    // destructor. Answering from the representation made `$text = null` inside a `try` an
    // opaque user-code boundary, which erased a global-backed closure fact nothing had touched.
    if let PhpType::Union(members) = php_type {
        return members.iter().any(php_type_cleanup_may_invoke_user_code);
    }
    match php_type.codegen_repr() {
        PhpType::Object(_) | PhpType::Mixed | PhpType::Iterable | PhpType::Callable => true,
        PhpType::Array(value) => php_type_cleanup_may_invoke_user_code(&value),
        PhpType::AssocArray { value, .. } => php_type_cleanup_may_invoke_user_code(&value),
        _ => false,
    }
}

/// Returns the value type an indexed or associative mutation may remove from its container.
pub(super) fn container_mutation_released_value_type(php_type: &PhpType) -> Option<PhpType> {
    match php_type.codegen_repr() {
        PhpType::Array(value) => Some(*value),
        PhpType::AssocArray { value, .. } => Some(*value),
        PhpType::Mixed => Some(PhpType::Mixed),
        _ => None,
    }
}

/// Returns whether one instruction can re-enter PHP outside a statically resolved direct call.
///
/// Direct `Call` instructions are closed through the user-function call graph instead. Treating
/// their deliberately broad default effects as an immediate opaque boundary would discard the
/// precise harmless-call summaries that closure binding relies on.
pub(super) fn instruction_has_opaque_user_code_boundary(
    op: Op,
    immediate: Option<&Immediate>,
    effects: Effects,
    operand_types: &[PhpType],
    local_type: Option<&PhpType>,
) -> bool {
    // HashUnset keeps conservative EIR effects, but this lowering fact only needs actual PHP
    // reentry. Scalar values and non-diagnostic keys cannot replace an unrelated global closure.
    if op == Op::HashUnset {
        let key_may_warn = operand_types.get(1).is_none_or(|key| {
            matches!(key.codegen_repr(), PhpType::Float | PhpType::Mixed)
        });
        let value_may_destruct = operand_types.first()
            .and_then(container_mutation_released_value_type)
            .is_none_or(|value| php_type_cleanup_may_invoke_user_code(&value));
        return key_may_warn || value_may_destruct;
    }
    // A release-family op carries the conservative `all()` default effects, so the effects test
    // below would call every one of them a boundary. Only the payload it retires decides: freeing
    // a string or an int slot cannot re-enter PHP, while a `Mixed`, object or object-bearing
    // container can run a destructor. Answering from the effects instead erased a global-backed
    // closure fact on `unset($number, $text)` and sent `Closure::bind` down the scope-less
    // runtime path for a closure nothing had touched.
    let releases_only = matches!(
        op,
        Op::Release
            | Op::ReleaseUnlessAliases
            | Op::ReleaseLocalSlot
            | Op::ReleaseRawLocalSlot
            | Op::ReleaseLocalRefCell
            | Op::StoreStaticLocal
            | Op::StoreRefCell
    );
    if !releases_only
        && op != Op::Call
        && effects.intersects(Effects::MAY_WARN | Effects::OUTPUT)
    {
        return true;
    }

    let released_type = match op {
        Op::Release | Op::ReleaseUnlessAliases => operand_types.first().cloned(),
        Op::ReleaseLocalSlot
        | Op::ReleaseRawLocalSlot
        | Op::ReleaseLocalRefCell
        | Op::StoreStaticLocal
        | Op::StoreRefCell => local_type.cloned(),
        Op::StoreGlobal | Op::StoreStaticProperty | Op::StoreReflectionStaticProperty => {
            return true;
        }
        Op::ArraySet | Op::HashSet | Op::HashSpread => operand_types
            .first()
            .and_then(container_mutation_released_value_type),
        Op::ArraySetMixedKey
        | Op::OffsetUnset
        | Op::AcquireRefCell
        | Op::MixedArrayAppend
        | Op::EvalScopeSet => return true,
        Op::CoreBuiltin => return core_builtin_registration_cleanup(immediate),
        // DescriptorArgSet writes only into a fresh internal argument container, after the
        // lowering-emitted duplicate-key guard. It cannot replace a live PHP value.
        _ => None,
    };
    if released_type
        .as_ref()
        .is_some_and(php_type_cleanup_may_invoke_user_code)
    {
        return true;
    }

    if opcode_has_opaque_user_code_target(op, immediate) {
        return true;
    }
    if matches!(op, Op::MixedCastString) {
        return true;
    }
    if op == Op::Cast
        && matches!(immediate, Some(Immediate::CastTarget(IrType::Str)))
        && operand_types
            .first()
            .is_some_and(php_type_may_reach_user_object)
    {
        return true;
    }
    runtime_call_may_invoke_implicit_user_code(immediate, operand_types)
}

/// Returns whether a type can directly or transitively contain an object with a PHP hook.
fn php_type_may_reach_user_object(php_type: &PhpType) -> bool {
    match php_type.codegen_repr() {
        PhpType::Object(_) | PhpType::Mixed | PhpType::Iterable => true,
        PhpType::Array(value) => php_type_may_reach_user_object(&value),
        PhpType::AssocArray { key, value } => {
            php_type_may_reach_user_object(&key) || php_type_may_reach_user_object(&value)
        }
        PhpType::Union(members) => members.iter().any(php_type_may_reach_user_object),
        _ => false,
    }
}

/// Returns whether a typed runtime operation can invoke an implicit PHP protocol method.
fn runtime_call_may_invoke_implicit_user_code(
    immediate: Option<&Immediate>,
    operand_types: &[PhpType],
) -> bool {
    let Some(Immediate::RuntimeCall(target)) = immediate else {
        return false;
    };
    match target {
        crate::ir::RuntimeCallTarget::ArrayFetchForWrite
            | crate::ir::RuntimeCallTarget::PropertyHashFetchForWrite
            | crate::ir::RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
            | crate::ir::RuntimeCallTarget::PendingAppendFetchForWrite
            | crate::ir::RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed => true,
        crate::ir::RuntimeCallTarget::Pcntl(
            crate::ir::PcntlRuntime::Signal | crate::ir::PcntlRuntime::SignalDispatch,
        ) => true,
        crate::ir::RuntimeCallTarget::Pcntl(crate::ir::PcntlRuntime::Exec) => {
            operand_types.iter().any(php_type_may_reach_user_object)
        }
        crate::ir::RuntimeCallTarget::Function(target)
        | crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. } => match target {
            crate::ir::RuntimeFnId::Count
            | crate::ir::RuntimeFnId::JsonEncode
            | crate::ir::RuntimeFnId::Printf
            | crate::ir::RuntimeFnId::Sprintf
            | crate::ir::RuntimeFnId::Vprintf
            | crate::ir::RuntimeFnId::Vsprintf
            | crate::ir::RuntimeFnId::Getenv => {
                operand_types.iter().any(php_type_may_reach_user_object)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Returns whether a Core operation can retire a registered handler and its captured values.
pub(super) fn core_builtin_registration_cleanup(immediate: Option<&Immediate>) -> bool {
    let Some(Immediate::I64(selector)) = immediate else {
        return false;
    };
    matches!(
        crate::ir::CoreBuiltinOp::from_i64(*selector),
        Some(
            crate::ir::CoreBuiltinOp::RestoreErrorHandler
                | crate::ir::CoreBuiltinOp::RestoreExceptionHandler
                | crate::ir::CoreBuiltinOp::SetErrorHandler
                | crate::ir::CoreBuiltinOp::SetExceptionHandler
        )
    )
}

/// Returns true when eval can replace a local value with an arbitrary boxed cell.
fn eval_barrier_can_widen(php_type: &PhpType) -> bool {
    !matches!(
        php_type.codegen_repr(),
        PhpType::Never | PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_)
    )
}

/// Converts an owner function name into a valid fragment for synthetic closure names.
fn closure_name_fragment(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

/// Returns the EIR return storage type for a function signature.
pub(crate) fn return_ir_type(php_type: &PhpType) -> IrType {
    let php_type = php_type.codegen_repr();
    match &php_type {
        PhpType::Void | PhpType::Never => IrType::Void,
        other => IrType::from_php(other),
    }
}

/// Returns the EIR storage type for an expression value.
pub(crate) fn value_ir_type(php_type: &PhpType) -> IrType {
    let php_type = php_type.codegen_repr();
    match &php_type {
        PhpType::Void | PhpType::Never => IrType::I64,
        other => IrType::from_php(other),
    }
}

/// Converts parsed type syntax into a conservative PHP type for fallback metadata.
pub(crate) fn type_expr_to_php_type(type_expr: &TypeExpr) -> PhpType {
    match type_expr {
        // Storage is a callable descriptor either way; the declared signature is checker-side.
        TypeExpr::CallableSig { .. } => PhpType::Callable,
        TypeExpr::Int => PhpType::Int,
        TypeExpr::Float => PhpType::Float,
        TypeExpr::Bool => PhpType::Bool,
        TypeExpr::False => PhpType::False,
        TypeExpr::Str => PhpType::Str,
        TypeExpr::Void => PhpType::Void,
        TypeExpr::Never => PhpType::Never,
        TypeExpr::Iterable => PhpType::Iterable,
        TypeExpr::Array(inner) => {
            PhpType::Array(Box::new(type_expr_to_php_type(inner).as_container_element()))
        }
        TypeExpr::AssocArray { key, value } => PhpType::AssocArray {
            key: Box::new(type_expr_to_php_type(key)),
            value: Box::new(type_expr_to_php_type(value).as_container_element()),
        },
        TypeExpr::Ptr(name) => {
            PhpType::Pointer(name.as_ref().map(|name| {
                if name.is_unqualified() {
                    crate::names::resolved_pointer_target_tag(name.as_str())
                } else {
                    name.as_str().to_string()
                }
            }))
        }
        TypeExpr::Buffer(inner) => PhpType::Buffer(Box::new(
            crate::types::width_type_from_type_expr(inner)
                .unwrap_or_else(|| type_expr_to_php_type(inner)),
        )),
        TypeExpr::Named(name) => named_type_expr_to_php_type(name.as_str()),
        // Lowering only ever sees instantiated classes, which are `Named`. Should one
        // arrive uninstantiated, its head is the class it denotes — conservative metadata,
        // which is all this fallback promises.
        TypeExpr::GenericClass { name, .. } => named_type_expr_to_php_type(name.as_str()),
        TypeExpr::Nullable(inner) => {
            PhpType::Union(vec![PhpType::Void, type_expr_to_php_type(inner)])
        }
        TypeExpr::Union(members) => {
            PhpType::Union(members.iter().map(type_expr_to_php_type).collect())
        }
        // An intersection value is an object pointer; type it as its first member.
        TypeExpr::Intersection(members) => members
            .first()
            .map(type_expr_to_php_type)
            .unwrap_or(PhpType::Mixed),
    }
}

/// Converts parser-owned named type hints that represent PHP built-ins before falling back to objects.
fn named_type_expr_to_php_type(name: &str) -> PhpType {
    match name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "array" => PhpType::php_array(),
        "callable" => PhpType::DeclaredCallable,
        "closure" => PhpType::Callable,
        "mixed" => PhpType::Mixed,
        "null" | "void" => PhpType::Void,
        "object" => PhpType::Object(String::new()),
        _ => PhpType::Object(name.to_string()),
    }
}

/// Returns true when a typed-array source must be boxed to `Array(Mixed)` before being stored
/// through a reference cell.
///
/// The cell's element type is `Mixed` (the property is declared `array`) but the source array's
/// elements are a concrete non-`Mixed` type, so each element must be boxed for the property's
/// `Array(Mixed)` reads to interpret the slots correctly. Empty / `Never`-element sources have
/// no element descriptors to box and are excluded.
fn ref_cell_needs_mixed_array_conversion(cell_ty: &PhpType, value_ty: &PhpType) -> bool {
    ref_cell_array_element_type(cell_ty)
        .is_some_and(|elem| elem == PhpType::Mixed)
        && ref_cell_array_element_type(value_ty)
            .is_some_and(|elem| !matches!(elem, PhpType::Mixed | PhpType::Never))
}

/// Returns the element type of an array-shaped PHP type (indexed or associative), if any.
fn ref_cell_array_element_type(ty: &PhpType) -> Option<PhpType> {
    match ty.codegen_repr() {
        PhpType::Array(elem) => Some(elem.codegen_repr()),
        PhpType::AssocArray { value, .. } => Some(value.codegen_repr()),
        _ => None,
    }
}

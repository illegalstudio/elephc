//! Purpose:
//! Small-function inliner (module-level EIR pass). Inlines `Call` and
//! `FunctionVariantCall` sites targeting user functions, and statically bound
//! `MethodCall` sites targeting instance methods. Bodies contain at most 24
//! non-Nop instructions for functions or 96 for methods, are non-recursive, have no
//! exception handler ops, are not generator or fiber wrappers, and expose a
//! provably ownership-safe destructor-free boundary/body.
//!
//! Called from:
//! - `crate::ir_passes::optimize_module` (gated by --ir-opt at call sites).
//!
//! Key details:
//! - Pure transform on &mut Module returning a change flag; clones only small
//!   callees; splices blocks at the call site using a continuation block param
//!   for the return join.
//! - Candidate callees are `module.functions` entries and the instance methods
//!   `methods::MethodTargets` binds statically (final class, final method, or no
//!   vtable slot); closures, builtins and externs are never inlined. Hosts include
//!   every body table. A method splice binds `$this` like any other borrowed
//!   argument, reproduces the call's receiver null check (`Call to a member
//!   function m() on null`), hides the method's local names from the host, and
//!   records the method's class in `Function::inlined_scopes` so scope-sensitive
//!   codegen still resolves properties as the method would. Method bodies are
//!   limited to frame-independent ops (see `methods`), and modules that can observe
//!   PHP frames through backtraces keep every method call.
//! - Recursion (direct or mutual, across functions and methods) is excluded up
//!   front via a call-graph cycle analysis, and a per-function fuel cap
//!   backstops termination. Call-site name
//!   resolution uses snapshots taken before mutation, so the rewrite loop never
//!   aliases `&Module` with the `&mut Function` it mutates.
//! - Callees are restricted to a destructor-free boundary/body (scalars, strings,
//!   and arrays/unions of destructor-free types; no by-ref/variadic params and no
//!   ref-cell/static/global/capture locals). The splice replaces `Return` with
//!   `Br`, bypassing the callee's implicit epilogue cleanup, so correctness is
//!   preserved two ways: (1) `transplant_callee_body` reproduces the callee's
//!   per-slot cleanup decisions only when all direct-returning paths transfer the
//!   same slot — parameter and uniformly directly-returned slots become
//!   `BorrowedTemp` (epilogue-excluded), ordinary refcounted internal locals stay
//!   `PhpLocal` so the host epilogue still frees them; (2) the destructor-free
//!   restriction makes the only residual difference — deferring those frees to the
//!   host epilogue — unobservable (no `__destruct`, no object identity).
//!   A cleanup-tracked non-parameter slot returned by move is excluded only when
//!   the callee cannot unwind: before its return, that slot still owns the value and
//!   must be released by the callee's exceptional-cleanup frame.
//!   Explicitly rooted method temporaries are also accepted when their complete
//!   lifetime is block-local and they are cleared before every outgoing edge.
//!   Other objects/closures/resources/`mixed`/`iterable` and by-ref params are excluded
//!   because their cleanup timing or aliasing cannot be reproduced by a value-copy splice.
//! - PHP concatenation builds intermediates in a frame-relative scratch buffer that
//!   every function rewinds at its statement boundaries (`ConcatReset`). A real call's
//!   separate frame protects the caller's in-flight scratch; a spliced body would run
//!   that rewind against the HOST's base and free scratch the host still holds. So a
//!   transplanted `ConcatReset` is neutralized to `Nop` (see `transplant_callee_body`)
//!   and the host reclaims at its own statement boundary.
//!   `call_string_args_are_stable` additionally requires every `Str` ARGUMENT to come
//!   from a non-scratch source (`const_str`/`load_local`). That rule was written as the
//!   whole protection and could not be: it says nothing about a callee with no
//!   parameters, nor about a sibling argument of the enclosing call, which is where the
//!   miscompile was actually found. It is kept as a conservative second line.
//! - Returns of the callee become `Br` to a continuation block carrying the
//!   result via a param when the call result is consumed; the original call is
//!   neutralized and parked in an unreachable block to keep value-def records
//!   consistent. IR stays validator-clean (the driver re-validates in debug).

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::ir::{
    collect_dispatch_groups, BasicBlock, BlockId, CoreBuiltinOp, DataId, DataPool, Effects, Function,
    FunctionVariantLabel, Immediate, InstId, Instruction, IrType, LocalKind, LocalSlotId, Module,
    Op, Ownership, Terminator, Value, ValueDef, ValueId,
};
use crate::ir_passes::cfg::has_exception_handlers;
use crate::ir_passes::dominance::compute_dominance;
use crate::ir_passes::loops::compute_loops;
use crate::ir_passes::rewrite::neutralize_to_nop;
use crate::types::PhpType; // used for void stores and plain-scalar checks

mod methods;
mod recursion;
mod temporaries;

/// Backstop cap on inlines performed into a single host. Recursive-cycle
/// exclusion already guarantees termination over the acyclic candidate graph;
/// this only bounds pathological code-size blowup and protects against bugs.
const MAX_INLINES_PER_FUNCTION: usize = 10_000;

/// Largest free-function body, in non-`Nop` instructions, the inliner splices.
const MAX_INLINE_INSTRUCTIONS: usize = 24;

/// Methods include receiver reads, packed address walks and explicit unwind roots.
/// Keep their expansion bounded while admitting an eight-field vertex writer.
const MAX_INLINE_METHOD_INSTRUCTIONS: usize = 96;

#[cfg(test)]
thread_local! {
    /// Function bodies `inline_small_functions` copied into its callee snapshot.
    pub(crate) static SNAPSHOT_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Applies the separate, bounded method budget without widening free-function inlining.
fn callee_fits_budget(callee: &Function, receiver: bool) -> bool {
    count_non_nop_instructions(callee) <= if receiver {
        MAX_INLINE_METHOD_INSTRUCTIONS
    } else {
        MAX_INLINE_INSTRUCTIONS
    }
}

/// Returns the per-host inline budget, overridable for measurement.
///
/// At the default a single host may absorb 10,000 callees of up to 24 instructions each —
/// a quarter of a million instructions spliced into one body — which is the shape the Symfony
/// `--web` build shows (`ReflectionParameter::getDefaultValue` emits 1.2 million assembly
/// lines). `ELEPHC_INLINE_BUDGET` exists to measure how much of that volume the inliner is
/// responsible for before deciding whether the cap should move.
fn inline_budget() -> usize {
    // Read once: every host of every round asks.
    static BUDGET: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        std::env::var("ELEPHC_INLINE_BUDGET")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(MAX_INLINES_PER_FUNCTION)
    })
}

/// Returns true if `n` is a direct user-function call opcode we consider for inlining.
fn is_user_call_op(op: Op) -> bool {
    matches!(op, Op::Call | Op::FunctionVariantCall)
}

/// Count non-Nop instructions for the size threshold.
fn count_non_nop_instructions(func: &Function) -> usize {
    func.instructions.iter().filter(|i| i.op != Op::Nop).count()
}

/// Resolves a call-site instruction's PHP callee name without borrowing the whole
/// `Module`, using snapshots taken before any host mutation. This keeps the inlining
/// loop free of `&Module`/`&mut Function` aliasing.
struct CallTargetResolver {
    /// Snapshot of `module.data.function_names`, indexed by `Immediate::Data`.
    function_names: Vec<String>,
    /// Snapshot of the include-variant dispatch groups, indexed by `FunctionVariantRef`.
    groups: Vec<FunctionVariantLabel>,
}

impl CallTargetResolver {
    /// Builds the resolver from an immutable borrow of the module, taken once up front.
    fn new(module: &Module) -> Self {
        CallTargetResolver {
            function_names: module.data.function_names.clone(),
            groups: collect_dispatch_groups(module),
        }
    }

    /// Resolves the callee PHP name for a `Call`/`FunctionVariantCall` instruction,
    /// mirroring `ir::function_variants::resolve_variant_callee_name` over the snapshots.
    fn resolve(&self, inst: &Instruction) -> Option<String> {
        if !is_user_call_op(inst.op) {
            return None;
        }
        match &inst.immediate {
            Some(Immediate::Data(did)) => self.function_names.get(did.as_raw() as usize).cloned(),
            Some(Immediate::FunctionVariantRef { group, variant }) => {
                let group = self.groups.get(*group as usize)?;
                group
                    .variants
                    .get(*variant as usize)
                    .cloned()
                    .or_else(|| (group.variants.len() == 1).then(|| group.variants[0].clone()))
            }
            _ => None,
        }
    }
}

/// Returns true when releasing a value of this PHP type can never run user-observable
/// code (it has no `__destruct` and transitively contains no object/closure/resource).
/// Freeing such a value is pure memory management, so the inliner may let the host
/// epilogue free an inlined callee's owned locals at a (possibly later) point without
/// changing observable behavior. Objects, packed classes, closures, resources, generic
/// `iterable`/`mixed`, and buffers are conservatively excluded; arrays/unions are safe
/// only when their element/member types are themselves destructor-free.
fn is_destructor_free(php_type: &PhpType) -> bool {
    match php_type {
        PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never
        | PhpType::Pointer(_)
        | PhpType::Narrow(_)
        | PhpType::TaggedScalar => true,
        PhpType::Array(element) => is_destructor_free(element),
        PhpType::AssocArray { value, .. } => is_destructor_free(value),
        PhpType::Union(members) => members.iter().all(is_destructor_free),
        PhpType::Iterable
        | PhpType::Mixed | PhpType::DeclaredCallable
        | PhpType::Buffer(_)
        | PhpType::Callable
        | PhpType::Object(_)
        | PhpType::Packed(_)
        | PhpType::Resource(_) => false,
    }
}

/// Returns true when the callee is safe to splice into a caller. The splice replaces the
/// callee's `return` with a `br`, bypassing the callee's implicit function-epilogue
/// cleanup; correctness is preserved by two things together:
///
/// 1. Every parameter, the return, and every local slot is **destructor-free**, so the
///    only behavioural difference — the *timing* of freeing the callee's owned internal
///    locals, which is deferred to the host epilogue — is unobservable (pure memory
///    management, no `__destruct`, no object identity).
/// 2. `transplant_callee_body` replicates the callee's per-slot cleanup *decisions*:
///    parameter slots and directly-returned slots (which the callee epilogue excludes,
///    because the argument is borrowed and the return value's ownership is moved out) are
///    transplanted as `BorrowedTemp` so the host epilogue ignores them; ordinary refcounted
///    internal locals stay `PhpLocal` so the host epilogue still frees them. This
///    is only allowed when direct-return cleanup is uniform across all return paths. A
///    cleanup-tracked non-parameter return slot additionally requires a non-unwinding body:
///    until the return executes, the slot remains an owner that an exceptional callee frame
///    would release, while the coarse transplanted exclusion cannot distinguish that state.
///
/// Method temporaries with an explicitly published and cleared block-local lifetime are an
/// additional safe case: their cleanup is never deferred, and their unwind records survive
/// the splice. `temporaries::scoped_temps` proves that shape before any type exemption.
///
/// By-ref/variadic parameters and special-kind locals (ref-cells, statics, globals,
/// captures, iterator/generator state) are excluded because they need aliasing/persistence
/// machinery the value-copy splice does not reproduce.
///
/// `receiver` marks a method callee: its first parameter (and slot) is the `$this` object,
/// exempt from the destructor-free rule. The receiver is a +0 borrow from the call site,
/// exactly like any other parameter: the callee never acquires, stores, or releases it, so
/// the splice cannot move the object's destructor. A method that returns or stores `$this`
/// is still refused, by the return-type rule and by `callee_mutates_lifetime_tracked_parameter`.
fn callee_is_inline_safe(callee: &Function, receiver: bool) -> bool {
    if callee.instructions.iter().any(|inst| {
        inst.op == Op::CoreBuiltin && inst.immediate == Some(Immediate::I64(
            crate::ir::CoreBuiltinOp::DiagnosticCallerLine.as_i64(),
        ))
    }) {
        return false;
    }
    if !is_destructor_free(&callee.return_php_type) {
        return false;
    }
    if callee_reports_at_an_injected_span(callee) {
        return false;
    }
    for (index, param) in callee.params.iter().enumerate() {
        if param.by_ref || param.variadic {
            return false;
        }
        if receiver && index == 0 {
            continue;
        }
        if !is_destructor_free(&param.php_type) {
            return false;
        }
    }
    let scoped_temps = if receiver { temporaries::scoped_temps(callee) } else { HashSet::default() };
    if !temporaries::owner_scopes_are_balanced(callee) { return false; }
    let receiver_slot = receiver.then(|| LocalSlotId::from_raw(0));
    for local in &callee.locals {
        if scoped_temps.contains(&local.id) { continue; }
        if !matches!(
            local.kind,
            LocalKind::PhpLocal
                | LocalKind::HiddenTemp
                | LocalKind::BorrowedTemp
                | LocalKind::NamedArgTemp
        ) {
            return false;
        }
        if receiver_slot == Some(local.id) {
            continue;
        }
        if !is_destructor_free(&local.php_type) {
            return false;
        }
    }
    if !direct_return_cleanup_is_inline_safe(callee) {
        return false;
    }
    if callee_has_unwindable_owned_direct_return_slot(callee) {
        return false;
    }
    true
}

/// Returns whether `callee` raises a `trigger_error` from compiler-generated (prelude) code.
///
/// Such a notice is an internal function's diagnostic: codegen reports it at the caller's
/// published location, and only a real `Call` publishes one. Splicing the body into a host
/// frame would keep the synthetic span with no call site left to report, so the call has to
/// stay a call.
fn callee_reports_at_an_injected_span(callee: &Function) -> bool {
    callee.instructions.iter().any(|inst| {
        inst.op == Op::CoreBuiltin
            && matches!(
                inst.immediate,
                Some(Immediate::I64(selector))
                    if CoreBuiltinOp::from_i64(selector) == Some(CoreBuiltinOp::TriggerError)
            )
            && inst.span.is_some_and(|span| !span.is_from_source())
    })
}

/// Returns `(saw_value, saw_void)` over the callee's `Return` terminators.
fn callee_return_shape(callee: &Function) -> (bool, bool) {
    let mut saw_value = false;
    let mut saw_void = false;
    for block in &callee.blocks {
        if let Some(Terminator::Return { value }) = &block.terminator {
            if value.is_some() {
                saw_value = true;
            } else {
                saw_void = true;
            }
        }
    }
    (saw_value, saw_void)
}

/// Returns whether `callee`'s CFG has a back edge — that is, whether its body can run a
/// statement more than once per call.
///
/// Uses the shared natural-loop analysis rather than a cheaper "does any terminator target
/// an earlier block" test, because block order in this EIR is not guaranteed to be
/// topological and that shortcut answers wrongly in both directions on a function with
/// `goto`-shaped control flow.
fn callee_contains_a_loop(callee: &Function) -> bool {
    let dominance = compute_dominance(callee);
    !compute_loops(callee, &dominance).is_empty()
}

/// Eligibility predicate per acceptance: size threshold, non-recursive (direct or
/// mutual), no try/catch, no generators/fibers, a 0-parameter entry block (EIR
/// convention), and a provably ownership-safe plain-scalar boundary/body so the
/// splice cannot leak refcounted state by skipping the callee epilogue.
///
/// `receiver` is true for a statically bound method body, whose `$this` parameter is the
/// one object `callee_is_inline_safe` accepts.
fn is_eligible_callee(callee: &Function, recursive: &HashSet<String>, receiver: bool) -> bool {
    if callee.flags.is_generator || callee.flags.is_fiber_wrapper || callee.flags.by_ref_return {
        return false;
    }
    // FTP prelude property accesses rely on the trusted origin of their own frame.
    if callee.flags.is_internal && crate::ftp_prelude::is_prelude_function(&callee.name) {
        return false;
    }
    // A by-value container parameter is privatized on entry into an owning shadow slot
    // (`ir_lower::context::privatize_container_param`), which is what gives PHP its by-value array
    // semantics. That shadow's `StoreLocal` was lowered at FUNCTION ENTRY, where the loop stack is
    // empty, so it carries no release-of-previous. Splice the body into a host LOOP and the shadow
    // is overwritten on every iteration without releasing what it held — an N-1 leak. Refuse to
    // inline such a callee until the inliner reproduces the ownership ABI itself (it would have to
    // emit a `Release` of each transplanted shadow on the continuation edge). Keeping `-O` and
    // `-O0` semantically identical is worth more than inlining these.
    if callee_has_by_value_container_param(callee) {
        return false;
    }
    // A LOOP IN THE CALLEE turns the deferral this pass accepts into an unbounded one.
    //
    // `transplant_callee_body` neutralizes the callee's per-statement `ConcatReset`, because
    // once the frames are merged it would free scratch the HOST still holds. The scratch it
    // no longer reclaims is then reclaimed at the host's next statement boundary — which for
    // a straight-line callee is a bounded wait, since a body under the size cap can only
    // produce a handful of intermediates.
    //
    // A loop breaks that argument: the whole loop runs inside ONE host statement, so the
    // wait is proportional to the iteration count. Under 64 KiB the cost is only scratch and
    // harmless; past it `__rt_concat_reserve` starts returning OWNED HEAP BLOCKS, and those
    // accumulate for the rest of the host statement. MEASURED on
    // `function s(int $n): int { for ($i = 0; $i < $n; $i++) { echo "y" . $i; } return $n; }`
    // at two million iterations: `--ir-opt=on` died with `Fatal error: heap memory
    // exhausted` where `--ir-opt=off` completed. An optimization that changes whether a
    // program finishes is not an optimization.
    //
    // THE BETTER FIX IS NOT THIS ONE, and is worth stating so the next reader does not have
    // to rediscover it: capture `_concat_off` into a host slot at the splice point and
    // rewrite the transplanted reset to rewind to THAT, rather than to nothing. The callee
    // would keep its per-statement reclamation while still being unable to reach the
    // caller's scratch. That needs a `ConcatReset` variant carrying a slot, so it is a
    // codegen change rather than an eligibility one; this gate is the conservative
    // equivalent, and it costs only the inlining of small looping callees.
    if callee_contains_a_loop(callee) {
        return false;
    }
    // A real PHP frame owns a lifetime-tracked by-value parameter before a source-level
    // assignment releases and replaces it. The inliner binds that slot as a borrow instead,
    // so transplanting the same write would release the caller's value and leave the new
    // owner in a cleanup-excluded slot. Keep the call boundary until the splice can reproduce
    // the parameter-prologue retain and path-sensitive return transfer.
    if callee_mutates_lifetime_tracked_parameter(callee) {
        return false;
    }
    // The same write can happen through a reference: a parameter handed to a by-reference
    // parameter is overwritten (and its old value released) by the inner callee.
    if !callee.by_ref_argument_param_slots.is_empty() {
        return false;
    }
    // A directly returned non-parameter local transfers its frame-owned value at the real
    // return boundary. The current splice marks the slot cleanup-excluded, but its continuation
    // parameter cannot distinguish that owner from a borrowed directly returned parameter.
    if callee_returns_lifetime_tracked_non_parameter_slot(callee) {
        return false;
    }
    if has_exception_handlers(callee) {
        return false;
    }
    if !callee_fits_budget(callee, receiver) {
        return false;
    }
    if recursive.contains(&callee.name) {
        return false;
    }
    if let Some(entry_block) = callee.blocks.get(callee.entry.as_raw() as usize) {
        if !entry_block.params.is_empty() {
            return false;
        }
    }
    if !callee_is_inline_safe(callee, receiver) {
        return false;
    }
    true
}

/// Traces a returned value back to the local slot it directly loads from (through
/// `load_local`, or an array/hash→mixed reboxing of one), mirroring codegen's
/// `direct_return_local_slot` so the inliner can identify slots the callee epilogue
/// would have excluded from cleanup (their ownership is moved into the return value).
fn trace_returned_slot(callee: &Function, value: ValueId) -> Option<LocalSlotId> {
    let mut visited = HashSet::default();
    trace_returned_slot_inner(callee, value, &mut visited)
}

/// Recursively traces forwarding return values back to the local slot they load.
fn trace_returned_slot_inner(
    callee: &Function,
    value: ValueId,
    visited: &mut HashSet<ValueId>,
) -> Option<LocalSlotId> {
    if !visited.insert(value) {
        return None;
    }
    let value = callee.value(value)?;
    let ValueDef::Instruction { inst, .. } = value.def else {
        return None;
    };
    let inst = callee.instruction(inst)?;
    match inst.op {
        Op::LoadLocal => match &inst.immediate {
            Some(Immediate::LocalSlot(slot)) => Some(*slot),
            _ => None,
        },
        Op::ArrayToMixed | Op::HashToMixed => {
            trace_returned_slot_inner(callee, *inst.operands.first()?, visited)
        }
        Op::Move | Op::Borrow => {
            trace_returned_slot_inner(callee, *inst.operands.first()?, visited)
        }
        _ => None,
    }
}

/// Returns true when the inliner's coarse local-kind remap can model return cleanup.
fn direct_return_cleanup_is_inline_safe(callee: &Function) -> bool {
    let mut expected_slot: Option<LocalSlotId> = None;
    let mut saw_non_slot_return = false;
    for block in &callee.blocks {
        let Some(Terminator::Return { value }) = &block.terminator else {
            continue;
        };
        let returned_slot = value.and_then(|value| trace_returned_slot(callee, value));
        match returned_slot {
            Some(_) if saw_non_slot_return => return false,
            Some(slot) => match expected_slot {
                Some(expected) if expected != slot => return false,
                Some(_) => {}
                None => expected_slot = Some(slot),
            },
            None if expected_slot.is_some() => return false,
            None => saw_non_slot_return = true,
        }
    }
    true
}

/// Collects the callee local slots that are directly returned by some `Return`
/// terminator. These must not be cleaned up after inlining (the value's ownership is
/// transferred to the caller via the continuation parameter), matching the callee
/// epilogue's directly-returned-slot exclusion.
fn callee_directly_returned_slots(callee: &Function) -> HashSet<LocalSlotId> {
    let mut slots = HashSet::default();
    for block in &callee.blocks {
        if let Some(Terminator::Return { value: Some(value) }) = &block.terminator {
            if let Some(slot) = trace_returned_slot(callee, *value) {
                slots.insert(slot);
            }
        }
    }
    slots
}

/// Returns the callee local slots that hold parameters (by name), which the callee
/// epilogue excludes from cleanup (arguments are borrowed, not owned by the callee).
fn callee_param_slots(callee: &Function) -> HashSet<LocalSlotId> {
    let param_names: HashSet<&str> = callee.params.iter().map(|p| p.name.as_str()).collect();
    callee
        .locals
        .iter()
        .filter(|local| {
            local
                .name
                .as_deref()
                .is_some_and(|name| param_names.contains(name))
        })
        .map(|local| local.id)
        .collect()
}

/// A written lifetime-tracked parameter needs its callee's owner semantics.
fn callee_mutates_lifetime_tracked_parameter(callee: &Function) -> bool {
    let parameter_slots = callee_param_slots(callee);
    callee.instructions.iter().any(|instruction| {
        if instruction.op != Op::StoreLocal { return false; }
        let Some(Immediate::LocalSlot(slot)) = instruction.immediate else { return false; };
        parameter_slots.contains(&slot)
            && callee.locals.get(slot.as_raw() as usize).is_some_and(|local| {
                Ownership::php_type_needs_lifetime_tracking(&local.php_type.codegen_repr())
            })
    })
}

/// A directly returned local can transfer ownership only at a real call boundary.
fn callee_returns_lifetime_tracked_non_parameter_slot(callee: &Function) -> bool {
    let parameter_slots = callee_param_slots(callee);
    callee_directly_returned_slots(callee).into_iter()
        .filter(|slot| !parameter_slots.contains(slot))
        .any(|slot| callee.locals.get(slot.as_raw() as usize).is_some_and(|local| {
            Ownership::php_type_needs_lifetime_tracking(&local.php_type.codegen_repr())
        }))
}

/// A borrowed parameter return needs the compiled call boundary's ownership marker.
fn callee_returns_lifetime_tracked_parameter_slot(callee: &Function) -> bool {
    let parameter_slots = callee_param_slots(callee);
    callee_directly_returned_slots(callee).into_iter()
        .filter(|slot| parameter_slots.contains(slot))
        .any(|slot| callee.locals.get(slot.as_raw() as usize).is_some_and(|local| {
            Ownership::php_type_needs_lifetime_tracking(&local.php_type.codegen_repr())
        }))
}

/// Returns true when inlining would erase exceptional cleanup for an owned return slot.
///
/// A non-parameter cleanup-tracked local is still owned by the callee until its `Return`
/// transfers the value. `transplant_callee_body` must exclude that slot from the host's
/// normal epilogue to avoid freeing the returned value, but that same coarse exclusion also
/// affects the host's exception callback. Keep an ordinary call whenever the callee can throw
/// or can exhaust heap/concat storage at a cdylib recovery boundary, so its own frame releases
/// the slot on unwind. Parameter slots are borrows from entry and do not have this conflict.
fn callee_has_unwindable_owned_direct_return_slot(callee: &Function) -> bool {
    let unwind_effects = Effects::MAY_THROW | Effects::ALLOC_HEAP | Effects::ALLOC_CONCAT;
    if !callee
        .instructions
        .iter()
        .any(|instruction| instruction.effects.intersects(unwind_effects))
    {
        return false;
    }

    let parameter_slots = callee_param_slots(callee);
    callee_directly_returned_slots(callee)
        .into_iter()
        .filter(|slot| !parameter_slots.contains(slot))
        .any(|slot| {
            callee
                .locals
                .get(slot.as_raw() as usize)
                .is_some_and(|local| {
                    matches!(
                        local.kind,
                        LocalKind::PhpLocal
                            | LocalKind::HiddenTemp
                            | LocalKind::OwnedTemp
                            | LocalKind::NamedArgTemp
                    ) && Ownership::php_type_needs_lifetime_tracking(&local.php_type)
                        && !callee.no_epilogue_cleanup_slots.contains(&slot)
                })
        })
}

/// Returns whether the call site's argument operands bind directly to the callee's
/// parameter slots with no coercion: one operand per parameter, each operand's storage
/// type matching its parameter's. This rejects calls whose arguments the callee prologue
/// would coerce (e.g. spread/named arguments materialized as boxed `mixed` values that a
/// typed parameter unboxes) — the inliner's plain `store_local` binding cannot reproduce
/// that coercion, so such sites are left as ordinary calls.
fn call_args_bind_directly(host: &Function, call_inst: &Instruction, callee: &Function) -> bool {
    if call_inst.operands.len() != callee.params.len() {
        return false;
    }
    call_inst
        .operands
        .iter()
        .zip(&callee.params)
        .all(|(operand, param)| {
            host.value(*operand)
                .is_some_and(|value| value.ir_type == param.ir_type)
        })
}

/// Returns whether every `Str`-typed argument is a value that provably lives outside the
/// global string-concat scratch buffer.
///
/// PHP string concatenation builds intermediate results in a frame-relative scratch
/// buffer that every function rewinds at its statement boundaries (`Op::ConcatReset`).
/// A `const_str` literal (persistent) and a `load_local` (already persisted into a slot)
/// are the only string sources guaranteed not to be scratch-resident; any other source
/// (e.g. a `str_concat` result passed directly) is conservatively treated as in-flight
/// and the site is left as an ordinary call.
///
/// THIS IS NO LONGER THE PROTECTION, and on its own it never was one. A transplanted
/// `concat_reset` rewinds the HOST frame and so endangers every scratch value live across
/// the splice, not just the ones this function can see: a callee with no parameters
/// satisfies it vacuously, and the value actually destroyed in the reported miscompile
/// was a sibling argument of the enclosing call, which is not an argument to the callee at
/// all. `transplant_callee_body` now neutralizes the reset, which covers all of those.
/// This check is retained as a conservative second line — relaxing it would widen the set
/// of inlined sites, which is a separate change with its own measurements.
fn call_string_args_are_stable(host: &Function, call_inst: &Instruction, callee: &Function) -> bool {
    for (operand, param) in call_inst.operands.iter().zip(&callee.params) {
        if param.ir_type != IrType::Str {
            continue;
        }
        let mut source = *operand;
        let stable = loop {
            let Some(def) = host.value(source).and_then(|value| match value.def {
                ValueDef::Instruction { inst, .. } => host.instruction(inst),
                _ => None,
            }) else { break false; };
            match def.op {
                Op::ConstStr | Op::LoadLocal => break true,
                // Argument lifetime pins preserve the same stable storage source.
                Op::Acquire | Op::Borrow if def.operands.len() == 1 => source = def.operands[0],
                _ => break false,
            }
        };
        if !stable {
            return false;
        }
    }
    true
}

/// Returns whether a specific call site can be inlined for `callee`: its return shape
/// must be uniform (all value or all void, never mixed and never absent) and, when the
/// site consumes a result, the callee must actually return a value. Selecting only such
/// sites lets `apply_inline_at_site` run infallibly.
fn site_is_inlinable(callee: &Function, has_result: bool, result_ownership: Ownership) -> bool {
    let (saw_value, saw_void) = callee_return_shape(callee);
    if saw_value && saw_void {
        return false; // mixed value/void returns
    }
    if !saw_value && !saw_void {
        return false; // no normal return (always throws / never returns)
    }
    if has_result && !saw_value {
        return false; // result consumed but callee returns void
    }
    // A borrowed parameter return keeps its caller owner at a real call boundary.
    // A MaybeOwned continuation normalizes that borrow to an owner, and the
    // host's ordinary assignment acquires it again, leaving the extra owner live.
    if result_ownership == Ownership::MaybeOwned
        && callee_returns_lifetime_tracked_parameter_slot(callee)
    {
        return false;
    }
    if !has_result
        && Ownership::php_type_needs_lifetime_tracking(&callee.return_php_type.codegen_repr())
    {
        // Dropping a scalar return is harmless. Dropping a lifetime-tracked return while
        // translating it to a zero-argument branch would abandon the callee's result owner.
        return false;
    }
    true
}

/// Build name -> index map over the user function table (module.functions only).
///
/// The entry function shares the name `main` with a user `function main()` but is no call
/// target, so it is skipped; the first function carrying a name wins, as in codegen's direct-call
/// resolution (`Module::function_or_closure_by_key`).
fn build_name_to_index(module: &Module) -> HashMap<String, usize> {
    let mut m = HashMap::default();
    for (i, f) in module.functions.iter().enumerate() {
        if f.flags.is_main {
            continue;
        }
        m.entry(f.name.clone()).or_insert(i);
    }
    m
}

/// Remap a single terminator's block targets and value operands according to maps.
pub(super) fn remap_terminator(
    mut term: Terminator,
    block_map: &HashMap<BlockId, BlockId>,
    value_map: &HashMap<ValueId, ValueId>,
) -> Terminator {
    match &mut term {
        Terminator::Br { target, args } => {
            if let Some(&nb) = block_map.get(target) {
                *target = nb;
            }
            for a in args.iter_mut() {
                if let Some(&nv) = value_map.get(a) {
                    *a = nv;
                }
            }
        }
        Terminator::CondBr {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            if let Some(&nv) = value_map.get(cond) {
                *cond = nv;
            }
            if let Some(&nb) = block_map.get(then_target) {
                *then_target = nb;
            }
            if let Some(&nb) = block_map.get(else_target) {
                *else_target = nb;
            }
            for a in then_args.iter_mut() {
                if let Some(&nv) = value_map.get(a) {
                    *a = nv;
                }
            }
            for a in else_args.iter_mut() {
                if let Some(&nv) = value_map.get(a) {
                    *a = nv;
                }
            }
        }
        Terminator::Switch {
            scrutinee,
            cases,
            default,
            default_args,
        } => {
            if let Some(&nv) = value_map.get(scrutinee) {
                *scrutinee = nv;
            }
            if let Some(&nb) = block_map.get(default) {
                *default = nb;
            }
            for c in cases.iter_mut() {
                if let Some(&nb) = block_map.get(&c.target) {
                    c.target = nb;
                }
                for a in c.args.iter_mut() {
                    if let Some(&nv) = value_map.get(a) {
                        *a = nv;
                    }
                }
            }
            for a in default_args.iter_mut() {
                if let Some(&nv) = value_map.get(a) {
                    *a = nv;
                }
            }
        }
        Terminator::Return { value } => {
            if let Some(v) = value.as_mut() {
                if let Some(&nv) = value_map.get(v) {
                    *v = nv;
                }
            }
        }
        Terminator::Throw { value } => {
            if let Some(&nv) = value_map.get(value) {
                *value = nv;
            }
        }
        Terminator::GeneratorSuspend {
            key,
            value,
            resume,
            resume_args,
        } => {
            if let Some(k) = key.as_mut() {
                if let Some(&nv) = value_map.get(k) {
                    *k = nv;
                }
            }
            if let Some(v) = value.as_mut() {
                if let Some(&nv) = value_map.get(v) {
                    *v = nv;
                }
            }
            if let Some(&nb) = block_map.get(resume) {
                *resume = nb;
            }
            for a in resume_args.iter_mut() {
                if let Some(&nv) = value_map.get(a) {
                    *a = nv;
                }
            }
        }
        Terminator::Fatal { .. } | Terminator::Unreachable => {}
    }
    term
}

/// Remap LocalSlot references inside an immediate (for cloned callee instrs).
pub(super) fn remap_immediate_local(imm: &mut Immediate, local_map: &HashMap<LocalSlotId, LocalSlotId>) {
    match imm {
        Immediate::LocalSlot(ls) => {
            if let Some(&nl) = local_map.get(ls) {
                *ls = nl;
            }
        }
        Immediate::LocalSlotPair { first, second }
        | Immediate::PropertyRefCell { first, second, .. } => {
            if let Some(&nl) = local_map.get(first) {
                *first = nl;
            }
            if let Some(&nl) = local_map.get(second) {
                *second = nl;
            }
        }
        Immediate::IterStart(metadata) => {
            // State is mandatory. Owner and origin are optional and independent: a transplanted
            // `IterStart` can name a `getIterator()` owner, a by-reference origin local, either,
            // or neither.
            if let Some(&remapped) = local_map.get(&metadata.state()) {
                metadata.set_state(remapped);
            }
            if let Some(owner) = metadata.owner() {
                if let Some(&remapped) = local_map.get(&owner) {
                    metadata.set_owner(Some(remapped));
                }
            }
            if let Some(origin) = metadata.origin() {
                if let Some(&remapped) = local_map.get(&origin) {
                    metadata.set_origin(Some(remapped));
                }
            }
        }
        _ => {}
    }
}

/// Clone callee body (blocks, values, instructions, locals) into host with fresh ids.
/// Returns maps (old->new) and the remapped entry block id.
///
/// `method` marks a statically bound method body. Its locals are renamed to compiler-generated
/// names, because they are frame storage of a call that no longer exists: left under their PHP
/// names, a transplanted `$this` would answer the host's by-name receiver lookups and a
/// transplanted parameter would join the host's eval scope and `get_defined_vars()`. Each
/// spliced instruction also records the method's class in `Function::inlined_scopes`, so that
/// codegen resolves its property reads in the scope the method body was written in.
fn transplant_callee_body(
    host: &mut Function,
    callee: &Function,
    method: bool,
) -> (HashMap<BlockId, BlockId>, HashMap<ValueId, ValueId>, HashMap<InstId, InstId>, HashMap<LocalSlotId, LocalSlotId>, BlockId) {
    let mut block_map: HashMap<BlockId, BlockId> = HashMap::default();
    let mut value_map: HashMap<ValueId, ValueId> = HashMap::default();
    let mut inst_map: HashMap<InstId, InstId> = HashMap::default();
    let mut local_map: HashMap<LocalSlotId, LocalSlotId> = HashMap::default();

    // Parameter slots and directly-returned slots are excluded from the callee's normal
    // epilogue cleanup (borrowed argument / ownership moved into the return value). The
    // host epilogue cleans owning local kinds, so transplant these slots as
    // `BorrowedTemp` to reproduce that exclusion; ordinary refcounted internal locals
    // keep their `PhpLocal` kind so the host epilogue still frees them (the only
    // difference is deferred timing, which is unobservable for the destructor-free
    // types we inline). Eligibility separately rejects unwindable callees with an owned
    // directly-returned slot, because before `Return` that slot still needs exceptional
    // cleanup and this coarse exclusion cannot represent the ownership state transition.
    let excluded_from_cleanup: HashSet<LocalSlotId> = callee_param_slots(callee)
        .into_iter()
        .chain(callee_directly_returned_slots(callee))
        .collect();

    // Clone locals first.
    for local in &callee.locals {
        let kind = if excluded_from_cleanup.contains(&local.id) {
            LocalKind::BorrowedTemp
        } else {
            local.kind
        };
        let name = if method {
            local.name.as_deref().map(crate::names::generated_local_name)
        } else {
            local.name.clone()
        };
        let new_id = host.add_local(name, local.ir_type, local.php_type.clone(), kind);
        if excluded_from_cleanup.contains(&local.id) {
            host.no_epilogue_cleanup_slots.insert(new_id);
        }
        local_map.insert(local.id, new_id);
    }
    for local in &callee.locals {
        host.locals[local_map[&local.id].as_raw() as usize].is_reference_argument_owner = local.is_reference_argument_owner;
        host.locals[local_map[&local.id].as_raw() as usize].ref_cell_owner =
            local.ref_cell_owner.map(|owner| local_map[&owner]);
    }

    // Create blocks + their param values (defs use final block ids).
    for block in &callee.blocks {
        let new_bid = BlockId::from_raw(host.blocks.len() as u32);
        block_map.insert(block.id, new_bid);

        let mut new_params: Vec<ValueId> = Vec::with_capacity(block.params.len());
        for (pidx, &old_pid) in block.params.iter().enumerate() {
            let old_v = callee.value(old_pid).expect("callee param value exists");
            let new_vid = ValueId::from_raw(host.values.len() as u32);
            value_map.insert(old_pid, new_vid);
            host.values.push(Value {
                ir_type: old_v.ir_type,
                php_type: old_v.php_type.clone(),
                def: ValueDef::BlockParam {
                    block: new_bid,
                    index: pidx as u16,
                },
                ownership: old_v.ownership,
            });
            new_params.push(new_vid);
        }
        host.blocks
            .push(BasicBlock::new(new_bid, block.name.clone(), new_params));
    }

    // Create instructions + their result values.
    for block in &callee.blocks {
        let new_bid = block_map[&block.id];
        for &old_iid in &block.instructions {
            let old_inst = callee.instruction(old_iid).expect("callee inst exists");
            let new_iid = InstId::from_raw(host.instructions.len() as u32);
            inst_map.insert(old_iid, new_iid);

            // A spliced method instruction keeps executing in the method's class, and a body
            // spliced into the callee earlier keeps the scope it was recorded with.
            let scope = callee
                .inlined_scopes
                .get(&old_iid)
                .cloned()
                .or_else(|| method.then(|| callee.lexical_class.clone()).flatten());
            if let Some(scope) = scope {
                if host.lexical_class.as_deref() != Some(scope.as_str()) {
                    host.inlined_scopes.insert(new_iid, scope);
                }
            }

            // Compute the instruction index inside block while we can.
            let inst_idx_in_block = host
                .block(new_bid)
                .map(|b| b.instructions.len() as u32)
                .unwrap_or(0);

            let new_res = if let Some(old_rid) = old_inst.result {
                let old_v = callee.value(old_rid).expect("callee result value");
                let new_vid = ValueId::from_raw(host.values.len() as u32);
                value_map.insert(old_rid, new_vid);
                host.values.push(Value {
                    ir_type: old_v.ir_type,
                    php_type: old_v.php_type.clone(),
                    def: ValueDef::Instruction {
                        block: new_bid,
                        index: inst_idx_in_block,
                        inst: new_iid,
                    },
                    ownership: old_v.ownership,
                });
                Some(new_vid)
            } else {
                None
            };

            let mut new_inst = old_inst.clone();
            new_inst.result = new_res;
            // A load whose effects were stripped was proven pure IN THE CALLEE,
            // and that proof does not travel. `immutable_local_loads` clears
            // `READS_LOCAL` from a load of a slot it can show is written once —
            // which a parameter of a small function always is. Spliced into a
            // caller's LOOP, that same slot is written once PER ITERATION, and
            // the load is no longer pure at all: LICM took the purity at face
            // value and hoisted `spin`'s `$rounds` read above the store that
            // gives it a value, so `while (…) { $t += spin(1000); }` ran the
            // inner `for ($i = 0; $i < $rounds; …)` against whatever the frame
            // held and never came back.
            //
            // Restored rather than re-proven: the pass runs again on the host
            // and will strip it a second time where it is still true, so being
            // conservative here costs a round, and being wrong costs the
            // program.
            if new_inst.op == Op::LoadLocal {
                new_inst.effects |= Op::LoadLocal.default_effects();
            }
            // A `concat_reset` MEANS "rewind the scratch buffer to MY frame's base", and
            // once the frames are merged that sentence points at the host's base instead.
            // The spliced statement then frees scratch the HOST is still holding: in
            // `printf("B:%s|%s\n", "'$v'", var_export(plain(), true))` the interpolated
            // first argument is live in scratch when `plain()`'s one-statement body is
            // spliced in, and its reset hands that memory back before `printf` reads it.
            // Reference prints `B:'garbage'|'2'`; elephc printed `B::garbage'|'2'`, the
            // temporary's first byte overwritten by the output being assembled on top of it.
            //
            // Neutralized rather than dropped, so every `ValueDef::Instruction { index }`
            // in the block keeps pointing at the same slot.
            //
            // NOTHING LEAKS. The scratch the callee allocated now belongs to the host's
            // statement, and the host rewinds at its own statement boundary — later than
            // the callee would have, which is the same deferral the inliner already accepts
            // for the locals it hands to the host epilogue.
            //
            // `call_string_args_are_stable` reasoned about this hazard for the callee's
            // own `Str` ARGUMENTS and stopped there, so a callee with no parameters at all
            // passed it trivially while a SIBLING argument of the enclosing call sat live
            // in scratch. That guard is now belt-and-braces; relaxing it would widen
            // inlining and belongs in its own change.
            if new_inst.op == Op::ConcatReset {
                new_inst.op = Op::Nop;
                new_inst.effects = Op::Nop.default_effects();
            }
            host.instructions.push(new_inst);
            // Re-borrow block only for append.
            host.block_mut(new_bid)
                .expect("block exists")
                .instructions
                .push(new_iid);
        }
    }

    // Patch operands and immediates inside transplanted instructions.
    // We scan from the first new instruction onward.
    let first_new_inst = host.instructions.len() - callee.instructions.len();
    for inst in host.instructions[first_new_inst..].iter_mut() {
        for op in &mut inst.operands {
            if let Some(&nv) = value_map.get(op) {
                *op = nv;
            }
        }
        if let Some(imm) = &mut inst.immediate {
            remap_immediate_local(imm, &local_map);
        }
    }

    // Set (remapped) terminators on the new blocks.
    let first_new_block = host.blocks.len() - callee.blocks.len();
    for (i, block) in callee.blocks.iter().enumerate() {
        let _new_bid = block_map[&block.id];
        let old_term = block.terminator.clone().expect("callee block terminated");
        let new_term = remap_terminator(old_term, &block_map, &value_map);
        host.blocks[first_new_block + i].terminator = Some(new_term);
    }

    let remapped_entry = block_map[&callee.entry];
    (block_map, value_map, inst_map, local_map, remapped_entry)
}

/// Perform the splice + return translation + result rewrite + neutralization for one site.
/// Returns true on success (always for eligible sites).
///
/// `method` is `Some` for a statically bound method body; see `MethodSplice`.
fn apply_inline_at_site(
    host: &mut Function,
    call_block_idx: usize,
    call_inst_id: InstId,
    callee: &Function,
    method: Option<MethodSplice>,
) -> bool {
    // Snapshot state before heavy mutation for the call site.
    let call_inst = host
        .instruction(call_inst_id)
        .expect("call inst present")
        .clone();
    // `site_is_inlinable` (checked before selection) guarantees the callee returns
    // uniformly and that a USED result implies a value-bearing return, so the splice
    // below is infallible: when `has_result` we join through a continuation param,
    // otherwise return values (if any) are dropped (they are plain scalars).
    // Void PHP calls can still define an unused I64/null result. That placeholder must not
    // demand a value from the callee's void Return; only actual consumers need a join value.
    let value_uses = crate::ir_passes::rewrite::count_value_uses(host);
    let has_result = !call_inst.result_type.is_void()
        && call_inst.result.is_some_and(|value| value_uses.contains_key(&value));
    let orig_result_vid = call_inst.result;

    // Split: keep pre, separate call + post tail.
    let call_block = &mut host.blocks[call_block_idx];
    let call_pos = call_block
        .instructions
        .iter()
        .position(|&iid| iid == call_inst_id)
        .expect("call in its block");
    let mut tail = call_block.instructions.split_off(call_pos);
    let _call_from_tail = tail.remove(0); // the call itself; we will not place it back in reachable

    // Neutralize but KEEP the original result claim on the inst so we can legally
    // place it into the unreachable dead block and satisfy the value's def record.
    if let Some(inst) = host.instruction_mut(call_inst_id) {
        neutralize_to_nop(inst);
        // do not clear inst.result here; the dead block will host the Nop+result
    }

    // Transplant callee body (adds blocks, values, instrs, locals, patches internal refs).
    let (_block_map, _value_map, _inst_map, local_map, remap_entry) =
        transplant_callee_body(host, callee, method.is_some());

    let transplanted_start = host.blocks.len() - callee.blocks.len();

    // Create continuation block. Uses a fresh param vid when call produced a result.
    let cont_id = BlockId::from_raw(host.blocks.len() as u32);
    let cont_name = format!("inline_cont_{}", call_block_idx);
    let mut cont_params: Vec<ValueId> = Vec::new();
    let cont_result_param: Option<ValueId> = if has_result {
        // fresh vid for join; we will RAUW the orig call result to this
        let vid = ValueId::from_raw(host.values.len() as u32);
        // php/ownership from the call site result value (still valid before we may have overwritten)
        let (ir_t, php_t, own) = if let Some(rid) = orig_result_vid {
            if let Some(v) = host.value(rid) {
                (v.ir_type, v.php_type.clone(), v.ownership)
            } else {
                (call_inst.result_type, call_inst.result_php_type.to_php(), call_inst.result_ownership)
            }
        } else {
            (call_inst.result_type, call_inst.result_php_type.to_php(), call_inst.result_ownership)
        };
        host.values.push(Value {
            ir_type: ir_t,
            php_type: php_t.clone(),
            def: ValueDef::BlockParam {
                block: cont_id,
                index: 0,
            },
            ownership: own,
        });
        cont_params.push(vid);
        Some(vid)
    } else {
        None
    };
    host.blocks
        .push(BasicBlock::new(cont_id, cont_name, cont_params));

    // Install post-call tail into continuation; fix value defs for moved result producers.
    {
        let contb = host.block_mut(cont_id).unwrap();
        contb.instructions = tail;
        let cont_instrs: Vec<(usize, InstId)> = contb
            .instructions
            .iter()
            .enumerate()
            .map(|(k, &iid)| (k, iid))
            .collect();
        for (local_idx, iid) in cont_instrs {
            if let Some(inst) = host.instruction(iid) {
                if let Some(rid) = inst.result {
                    if let Some(v) = host.values.get_mut(rid.as_raw() as usize) {
                        if let ValueDef::Instruction { block, index, .. } = &mut v.def {
                            *block = cont_id;
                            *index = local_idx as u32;
                        }
                    }
                }
            }
        }
    }

    // Move original terminator of call block onto the cont.
    let old_term = host.blocks[call_block_idx]
        .terminator
        .take()
        .expect("call block had terminator");
    host.blocks[call_block_idx].terminator = None;
    host.block_mut(cont_id).unwrap().terminator = Some(old_term);

    // Bind the call arguments (already evaluated into pre values) into the
    // remapped param local slots. The transplanted body uses load_local on those
    // slots (as seen in real lowered EIR); the stores make the values visible.
    {
        let call_operands = call_inst.operands.clone();
        for (i, arg_vid) in call_operands.into_iter().enumerate() {
            if i >= callee.params.len() {
                break;
            }
            let old_slot = LocalSlotId::from_raw(i as u32);
            if let Some(&new_slot) = local_map.get(&old_slot) {
                let store_iid = InstId::from_raw(host.instructions.len() as u32);
                let store_inst = Instruction::new(
                    Op::StoreLocal,
                    vec![arg_vid],
                    Some(Immediate::LocalSlot(new_slot)),
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                    Op::StoreLocal.default_effects(),
                    None,
                );
                host.instructions.push(store_inst);
                host.blocks[call_block_idx].instructions.push(store_iid);
            }
        }
    }

    // Wire pre (call block) to jump into transplanted callee entry (always 0 args;
    // entry blocks never carry params in this EIR).
    host.blocks[call_block_idx].terminator = Some(Terminator::Br {
        target: remap_entry,
        args: Vec::new(),
    });

    // Translate ONLY Returns inside the just-transplanted callee blocks (not
    // original host blocks or prior inlines) into Br to our cont.
    let cont_idx = host.blocks.len() - 1;
    for bidx in transplanted_start..cont_idx {
        let blk = &mut host.blocks[bidx];
        if let Some(term) = blk.terminator.as_mut() {
            if let Terminator::Return { value } = term {
                let args = if has_result {
                    if let Some(rv) = value.take() {
                        vec![rv]
                    } else {
                        vec![]
                    }
                } else {
                    let _ = value.take();
                    vec![]
                };
                *term = Terminator::Br {
                    target: cont_id,
                    args,
                };
            }
        }
    }

    // Rewrite uses of the original call result to the cont param (if any).
    if let (Some(cr), Some(cp)) = (orig_result_vid, cont_result_param) {
        let mut m = HashMap::default();
        m.insert(cr, cp);
        crate::ir_passes::rewrite::replace_all_uses(host, &m);
    }

    // Attach the neutralized call instruction to a fresh unreachable block so its
    // result value definition record remains consistent with placement (even if
    // result uses were rewritten away).
    let dead_id = BlockId::from_raw(host.blocks.len() as u32);
    let mut dead = BasicBlock::new(dead_id, "inline_dead_call".to_string(), vec![]);
    dead.instructions.push(call_inst_id);
    dead.terminator = Some(Terminator::Unreachable);
    host.blocks.push(dead);

    // Always repair the def for the original call result vid (if any) to point into dead.
    if let Some(rid) = orig_result_vid {
        if let Some(v) = host.values.get_mut(rid.as_raw() as usize) {
            if let ValueDef::Instruction { block, index, .. } = &mut v.def {
                *block = dead_id;
                *index = 0;
            }
        }
    }

    // A real method call checks its receiver before entering the body; the splice keeps
    // that check, ahead of every callee instruction and after the arguments it evaluated.
    if let Some(message) = method.and_then(|splice| splice.null_receiver_message) {
        emit_receiver_null_guard(host, call_block_idx, &call_inst, remap_entry, message);
    }

    // No local re-validation here: the driver re-validates the whole module after
    // `inline_small_functions` (and every function after each pass) in debug builds,
    // so we avoid paying for `validate_function` — or panicking — in `--release`.
    true
}

/// What a method splice adds to the ordinary function splice.
struct MethodSplice {
    /// Interned `Call to a member function m() on null` message for the receiver check, or
    /// `None` when the receiver is the host method's own `$this`, which is never null.
    null_receiver_message: Option<DataId>,
}

/// Prepares the method-specific half of a splice for the `method_call` at `call`.
///
/// The message spells the method exactly as the call site does, matching the `Error` codegen's
/// own receiver guard raises (`emit_method_call_on_null_fatal`).
fn method_splice(host: &Function, call: InstId, data: &mut DataPool) -> MethodSplice {
    let inst = host.instruction(call).expect("selected method call exists");
    let receiver = *inst
        .operands
        .first()
        .expect("a resolved method call carries its receiver");
    if methods::receiver_is_host_this(host, receiver) {
        return MethodSplice { null_receiver_message: None };
    }
    let method = methods::call_method_name(inst, &data.strings)
        .unwrap_or_default()
        .to_string();
    let message = data.intern_string(&format!("Call to a member function {method}() on null"));
    MethodSplice { null_receiver_message: Some(message) }
}

/// Replaces the call block's jump into a spliced method body with the receiver null check a
/// real call performs: a null receiver raises the catchable `Error` (or the uncaught fatal)
/// through `throw_error`, exactly as `guard_static_method_receiver` does, and every other
/// receiver enters the body.
fn emit_receiver_null_guard(
    host: &mut Function,
    call_block_idx: usize,
    call_inst: &Instruction,
    callee_entry: BlockId,
    message: DataId,
) {
    let receiver = call_inst.operands[0];
    let call_block = host.blocks[call_block_idx].id;

    let is_null_inst = InstId::from_raw(host.instructions.len() as u32);
    let is_null = ValueId::from_raw(host.values.len() as u32);
    let index = host.blocks[call_block_idx].instructions.len() as u32;
    host.values.push(Value {
        ir_type: IrType::I64,
        php_type: PhpType::Bool,
        def: ValueDef::Instruction {
            block: call_block,
            index,
            inst: is_null_inst,
        },
        ownership: Ownership::NonHeap,
    });
    host.instructions.push(Instruction::new(
        Op::IsNull,
        vec![receiver],
        None,
        Some(is_null),
        IrType::I64,
        PhpType::Bool,
        Ownership::NonHeap,
        Op::IsNull.default_effects(),
        call_inst.span,
    ));
    host.blocks[call_block_idx].instructions.push(is_null_inst);

    let null_block = BlockId::from_raw(host.blocks.len() as u32);
    let throw_inst = InstId::from_raw(host.instructions.len() as u32);
    host.instructions.push(Instruction::new(
        Op::ThrowError,
        Vec::new(),
        Some(Immediate::Data(message)),
        None,
        IrType::Void,
        PhpType::Void,
        Ownership::NonHeap,
        Op::ThrowError.default_effects(),
        call_inst.span,
    ));
    let mut block = BasicBlock::new(null_block, "inline_null_receiver".to_string(), Vec::new());
    block.instructions.push(throw_inst);
    block.terminator = Some(Terminator::Unreachable);
    host.blocks.push(block);

    host.blocks[call_block_idx].terminator = Some(Terminator::CondBr {
        cond: is_null,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: callee_entry,
        else_args: Vec::new(),
    });
}

/// Callee tables and analyses shared by every host of one inliner round.
///
/// Everything here is an owned pre-mutation snapshot, so hosts can be borrowed mutably
/// while it is read.
struct Callees<'a> {
    /// Snapshot of `module.functions`, indexed by `CalleeRef::Function`: only the functions
    /// within the inlining budget, the others (`None`) are never candidates.
    functions: &'a [Option<Function>],
    /// Function name to its index in `functions`.
    name_to_idx: &'a HashMap<String, usize>,
    /// Function call-site name resolution.
    resolver: &'a CallTargetResolver,
    /// Statically bound method targets and their body snapshots.
    methods: &'a methods::MethodTargets,
    /// Names of recursive callees, which are never inlined.
    recursive: &'a HashSet<String>,
    /// [`is_eligible_callee`] per candidate. It reads only the snapshot body, so one answer
    /// serves every site of every host; asked per site, its loop analysis of the callee was
    /// recomputed at each call of a Symfony demo build.
    eligibility: std::cell::RefCell<HashMap<(bool, usize), bool>>,
    /// [`callee_stores_a_refcounted_local`] per candidate, for the same reason.
    stores_refcounted: std::cell::RefCell<HashMap<(bool, usize), bool>>,
}

/// One resolved inline candidate: a free function or a statically bound method body.
#[derive(Clone, Copy)]
enum CalleeRef {
    /// Index into `Callees::functions`.
    Function(usize),
    /// Index into `MethodTargets::bodies`.
    Method(usize),
}

impl CalleeRef {
    /// A key naming the candidate within one inliner round.
    fn key(self) -> (bool, usize) {
        match self {
            CalleeRef::Function(index) => (false, index),
            CalleeRef::Method(index) => (true, index),
        }
    }
}

impl Callees<'_> {
    /// Whether the candidate may be inlined at all, answered once per round.
    fn eligible(&self, callee: CalleeRef) -> bool {
        if let Some(&known) = self.eligibility.borrow().get(&callee.key()) {
            return known;
        }
        let receiver = matches!(callee, CalleeRef::Method(_));
        let answer = is_eligible_callee(self.body(callee), self.recursive, receiver);
        self.eligibility.borrow_mut().insert(callee.key(), answer);
        answer
    }

    /// Whether the candidate stores release-requiring storage into a local, answered once per
    /// round.
    fn stores_a_refcounted_local(&self, callee: CalleeRef) -> bool {
        if let Some(&known) = self.stores_refcounted.borrow().get(&callee.key()) {
            return known;
        }
        let answer = callee_stores_a_refcounted_local(self.body(callee));
        self.stores_refcounted.borrow_mut().insert(callee.key(), answer);
        answer
    }

    /// Resolves a call-site instruction to the snapshot body it would execute, if any.
    fn resolve(&self, host: &Function, inst: &Instruction, strings: &[String]) -> Option<CalleeRef> {
        if is_user_call_op(inst.op) {
            let name = self.resolver.resolve(inst)?;
            return self
                .name_to_idx
                .get(&name)
                .filter(|&&index| self.functions[index].is_some())
                .map(|&index| CalleeRef::Function(index));
        }
        self.methods
            .resolve(host, inst, strings)
            .map(CalleeRef::Method)
    }

    /// Returns the snapshot body of a resolved candidate.
    fn body(&self, callee: CalleeRef) -> &Function {
        match callee {
            CalleeRef::Function(index) => self.functions[index]
                .as_ref()
                .expect("`resolve` names only snapshotted functions"),
            CalleeRef::Method(index) => &self.methods.bodies()[index],
        }
    }
}

/// Scan one host and inline all eligible call sites, re-scanning after each splice.
///
/// Resolution uses the pre-built `callees` snapshots, so the loop never borrows the
/// surrounding `Module` and can hold `&mut Function` soundly; `data` is the module literal
/// pool, read for method names and extended with method splices' null-receiver messages. Site
/// selection only picks sites for which `apply_inline_at_site` is infallible. The
/// `fuel` cap backstops termination; recursive callees are already excluded.
fn inline_into_function(host: &mut Function, callees: &Callees<'_>, data: &mut DataPool) -> bool {
    let mut any = false;
    let mut fuel = inline_budget();
    loop {
        // Recompute after every splice because an inlined body can add blocks to
        // an existing loop and can itself contain further eligible call sites. Both analyses
        // are built only when a site needs them: most hosts have no eligible call at all, and
        // their loop and use analyses were a few percent of a Symfony demo build.
        let mut loops = None;
        let mut value_uses = None;
        let mut site: Option<(usize, InstId, CalleeRef)> = None; // (block_idx, inst_id, callee)
        'search: for (bidx, block) in host.blocks.iter().enumerate() {
            for &iid in &block.instructions {
                let Some(inst) = host.instruction(iid) else {
                    continue;
                };
                let Some(target) = callees.resolve(host, inst, &data.strings) else {
                    continue;
                };
                if !callees.eligible(target) {
                    continue;
                }
                let callee = callees.body(target);
                let has_result = !inst.result_type.is_void()
                    && inst.result.is_some_and(|value| {
                        value_uses
                            .get_or_insert_with(|| crate::ir_passes::rewrite::count_value_uses(host))
                            .contains_key(&value)
                    });
                if site_is_inlinable(callee, has_result, inst.result_ownership)
                    && call_args_bind_directly(host, inst, callee)
                    && call_string_args_are_stable(host, inst, callee)
                    && (!callees.stores_a_refcounted_local(target)
                        || loops
                            .get_or_insert_with(|| compute_loops(host, &compute_dominance(host)))
                            .loop_depth(block.id)
                            == 0)
                {
                    site = Some((bidx, iid, target));
                    break 'search;
                }
            }
        }
        let Some((bidx, iid, target)) = site else {
            break;
        };
        if fuel == 0 {
            // Backstop only: cycle exclusion already guarantees termination, so a
            // real program never exhausts this fuel before running out of sites.
            break;
        }
        fuel -= 1;
        let callee = callees.body(target).clone();
        let method = match target {
            CalleeRef::Function(_) => None,
            CalleeRef::Method(_) => Some(method_splice(host, iid, data)),
        };
        apply_inline_at_site(host, bidx, iid, &callee, method);
        any = true;
        // Re-scan to find subsequent sites in the updated structure.
    }
    any
}

/// Entry point: inline eligible small functions and statically bound methods at call sites.
/// Processes user functions, methods, closures etc. as hosts; candidates are
/// `module.functions` and the method bodies `methods::MethodTargets` selects. Resolution data
/// and the recursive-callee set are snapshotted up front, so the mutating loop borrows the
/// body tables and the literal pool disjointly (no `unsafe`).
pub(crate) fn inline_small_functions(module: &mut Module) -> bool {
    if module.functions.is_empty() {
        return false;
    }
    let name_to_idx = build_name_to_index(module);
    let resolver = CallTargetResolver::new(module);
    let methods = methods::MethodTargets::new(module);

    // Snapshot callee bodies once; we only inline from the pre-mutation bodies, and repeated
    // inlining inside one host re-scans the updated host only. Only a body within the budget
    // can be inlined, so only those are copied: cloning every function was ~540 samples of a
    // sampled one-core Symfony demo build.
    let callee_snapshots: Vec<Option<Function>> = module
        .functions
        .iter()
        .map(|function| {
            callee_fits_budget(function, false).then(|| {
                #[cfg(test)]
                SNAPSHOT_CLONES.with(|count| count.set(count.get() + 1));
                function.clone()
            })
        })
        .collect();
    let recursive = recursion::compute_recursive_callees(module, &name_to_idx, &resolver, &methods);
    let callees = Callees {
        functions: &callee_snapshots,
        name_to_idx: &name_to_idx,
        resolver: &resolver,
        methods: &methods,
        recursive: &recursive,
        eligibility: Default::default(),
        stores_refcounted: Default::default(),
    };

    // Every body table can host call sites to small helpers. They are distinct module
    // fields from the literal pool, so iterating them mutably beside it is sound.
    let Module {
        functions,
        class_methods,
        closures,
        fiber_wrappers,
        callback_wrappers,
        extern_callback_trampolines,
        runtime_callable_invokers,
        data,
        ..
    } = module;
    let mut changed = false;
    for host in functions
        .iter_mut()
        .chain(class_methods.iter_mut())
        .chain(closures.iter_mut())
        .chain(fiber_wrappers.iter_mut())
        .chain(callback_wrappers.iter_mut())
        .chain(extern_callback_trampolines.iter_mut())
        .chain(runtime_callable_invokers.iter_mut())
    {
        if inline_into_function(host, &callees, data) {
            changed = true;
        }
    }
    changed
}

/// Whether the callee stores release-requiring refcounted storage into one of its locals.
///
/// A call site inside a loop refuses such a callee because its store carries no
/// release-of-previous: it was lowered outside any loop in the original callee.
/// Splicing the store into the caller loop would overwrite the transplanted slot
/// on every iteration and abandon its previous value. Calls outside loops remain
/// eligible, preserving the established inline cleanup path for ordinary calls.
///
/// Deliberately shaped on the store rather than on the local's declared type: a
/// slot whose type is `mixed` can still hold a hash at run time, while a string
/// local carries refcounted storage directly. The stored value's ownership and
/// storage type decide whether an overwrite can abandon anything.
///
/// `may_require_release()` rather than an exact `Owned`, so `MaybeOwned` values
/// are refused too. `is_refcounted_storage()` keeps the storage classification
/// shared with EIR instead of duplicating a partial list here.
fn callee_stores_a_refcounted_local(callee: &Function) -> bool {
    let scoped_temps = temporaries::scoped_temps(callee);
    callee.instructions.iter().any(|inst| {
        inst.op == Op::StoreLocal
            && !matches!(inst.immediate, Some(Immediate::LocalSlot(slot)) if scoped_temps.contains(&slot))
            && inst.operands.iter().any(|operand| {
                callee.value(*operand).is_some_and(|value| {
                    value.ownership.may_require_release()
                        && value.ir_type.is_refcounted_storage()
                })
            })
    })
}

/// Returns whether a callee takes a by-value parameter with an owning entry shadow.
///
/// Such a parameter is privatized into an owning shadow slot at function entry, and that shadow
/// cannot currently be transplanted safely into a host loop; see the gate in `is_eligible_callee`.
fn callee_has_by_value_container_param(callee: &Function) -> bool {
    callee.params.iter().any(|param| {
        crate::types::FunctionSig::parameter_needs_owned_shadow(&param.php_type, param.by_ref)
    })
}

#[cfg(test)]
#[path = "tests/inline_string_stability_test.rs"]
mod string_stability_tests;

#[cfg(test)]
mod tests {
    use super::remap_immediate_local;
    use crate::ir::{Immediate, IterStartMetadata, LocalSlotId};
    use crate::fast_hash::FastMap as HashMap;

    /// Transplanting a callee remaps the optional IterStart owner onto the host slot.
    #[test]
    fn remaps_iter_start_owner_slot() {
        let mut immediate = Immediate::IterStart(IterStartMetadata::new(
            LocalSlotId::from_raw(0),
            true,
            Some(LocalSlotId::from_raw(3)),
            None,
        ));
        let mut local_map = HashMap::default();
        local_map.insert(LocalSlotId::from_raw(3), LocalSlotId::from_raw(11));
        remap_immediate_local(&mut immediate, &local_map);
        assert_eq!(
            immediate,
            Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(0),
                true,
                Some(LocalSlotId::from_raw(11)),
                None,
            ))
        );
    }

    /// Transplanting a callee remaps the by-reference origin slot onto the host slot.
    #[test]
    fn remaps_iter_start_origin_slot() {
        let mut immediate = Immediate::IterStart(IterStartMetadata::new(
            LocalSlotId::from_raw(0),
            true,
            None,
            Some(LocalSlotId::from_raw(5)),
        ));
        let mut local_map = HashMap::default();
        local_map.insert(LocalSlotId::from_raw(5), LocalSlotId::from_raw(21));
        remap_immediate_local(&mut immediate, &local_map);
        assert_eq!(
            immediate,
            Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(0),
                true,
                None,
                Some(LocalSlotId::from_raw(21)),
            ))
        );
    }

    /// Owner and origin are remapped independently when both are present.
    #[test]
    fn remaps_iter_start_owner_and_origin_independently() {
        let mut immediate = Immediate::IterStart(IterStartMetadata::new(
            LocalSlotId::from_raw(0),
            true,
            Some(LocalSlotId::from_raw(3)),
            Some(LocalSlotId::from_raw(5)),
        ));
        let mut local_map = HashMap::default();
        local_map.insert(LocalSlotId::from_raw(3), LocalSlotId::from_raw(11));
        local_map.insert(LocalSlotId::from_raw(5), LocalSlotId::from_raw(21));
        remap_immediate_local(&mut immediate, &local_map);
        assert_eq!(
            immediate,
            Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(0),
                true,
                Some(LocalSlotId::from_raw(11)),
                Some(LocalSlotId::from_raw(21)),
            ))
        );
    }

    /// A slot missing from the map is left alone even when its sibling is remapped.
    #[test]
    fn leaves_unmapped_iter_start_slots_untouched() {
        let mut immediate = Immediate::IterStart(IterStartMetadata::new(
            LocalSlotId::from_raw(0),
            true,
            Some(LocalSlotId::from_raw(3)),
            Some(LocalSlotId::from_raw(5)),
        ));
        let mut local_map = HashMap::default();
        local_map.insert(LocalSlotId::from_raw(5), LocalSlotId::from_raw(21));
        remap_immediate_local(&mut immediate, &local_map);
        assert_eq!(
            immediate,
            Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(0),
                true,
                Some(LocalSlotId::from_raw(3)),
                Some(LocalSlotId::from_raw(21)),
            ))
        );
    }

    /// An IterStart without optional slots still remaps its mandatory state slot.
    #[test]
    fn remaps_iter_start_without_owner() {
        let mut immediate = Immediate::IterStart(IterStartMetadata::new(
            LocalSlotId::from_raw(0),
            false,
            None,
            None,
        ));
        let mut local_map = HashMap::default();
        local_map.insert(LocalSlotId::from_raw(0), LocalSlotId::from_raw(4));
        remap_immediate_local(&mut immediate, &local_map);
        assert_eq!(
            immediate,
            Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(4),
                false,
                None,
                None,
            ))
        );
    }
}

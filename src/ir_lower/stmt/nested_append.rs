//! Purpose:
//! Recognizes the statement group a nested append (`$a[$k][] = $v`) desugars to, and lowers it
//! as a fused, auto-vivifying, in-place append instead of a read/copy/write-back.
//!
//! Called from:
//! - `crate::ir_lower::stmt::lower_stmt()`, on `StmtKind::Synthetic`.
//!
//! Key details:
//! - The parser eagerly desugars EVERY nested append, at parse time, into a
//!   read / push / write-back triple wrapped in a `StmtKind::Synthetic`
//!   (`crate::parser::stmt::assign::postfix::lower_nested_append_assignment`). Neither the
//!   checker nor IR lowering ever sees a "nested append" node. That desugar has two defects
//!   this module fixes, and it is the only place they can be fixed without a new AST node:
//!
//!   1. **It loses data.** The first push into any bucket is a *miss*: nothing auto-vivifies
//!      the missing inner array the way PHP does. On a `Mixed` bucket the miss reads back a
//!      boxed null and the append silently drops the value; on a concretely-typed bucket it
//!      reads back the missing-key sentinel. `$g = []; $g["k"][] = 1;` printed `count() == 0`.
//!   2. **It is quadratic.** The read leaves the bucket owned twice (the container slot and the
//!      temporary), so the push copy-on-write clones the whole bucket — O(length) per push,
//!      O(n^2) over a growing bucket. `Op::SlotDetach` nulls the slot between the read and the
//!      push, dropping the count back to one so the append mutates in place.
//!
//! - Recognition has two locks that PHP source cannot forge: the `StmtKind::Synthetic` wrapper
//!   (no surface syntax) and the temporary's reserved `NESTED_APPEND_TEMP_PREFIX` (not a legal
//!   PHP identifier). The prefix is what distinguishes this group from the `.=` / `+=` desugars,
//!   which emit the same statement shapes from the same lowerer.
//! - Anything it does not recognize **fails open** to `lower_block`, i.e. to today's lowering,
//!   bit for bit. That is deliberate: the scope gate below is narrow on purpose.

use crate::ir::{IrHeapKind, IrType, Op};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::ir_lower::expr::{lower_expr, type_satisfies_array_access_for_ir};
use crate::parser::ast::{
    Expr, ExprKind, StaticReceiver, Stmt, StmtKind, NESTED_APPEND_TEMP_PREFIX,
};
use crate::span::Span;
use crate::types::PhpType;

mod boxed;

/// A `StmtKind::Synthetic` body proven to be a nested append this module can fuse.
///
/// `prefix` holds the stabilization assignments the parser hoists when the key expression is
/// not replayable (`$a[f()][] = 1` yields more than three statements), so the group is matched
/// as a *suffix*, never by a length check.
pub(super) struct NestedAppendGroup<'a> {
    prefix: &'a [Stmt],
    read: &'a Stmt,
    push: &'a Stmt,
    write_back: &'a Stmt,
    base: BaseKind<'a>,
    index: &'a Expr,
}
/// What the nested append's outer container is.
///
/// The distinction is not cosmetic. `Op::SlotDetach` republishes the container pointer through
/// `source_load_local_slot`, which only resolves a LOCAL slot — `__rt_hash_set` may rehash the
/// table and hand back a new pointer, and on a property base that pointer would never make it back
/// into the property, leaving it stale. So a property base gets the auto-vivification (which is the
/// data-loss fix) but NOT the detach (which is the O(n^2) fix). Correctness first; the property
/// base stays quadratic until the detach can republish through a property store.
#[derive(Clone, Copy)]
enum BaseKind<'a> {
    Local(&'a str),
    Property {
        object: &'a Expr,
        property: &'a str,
    },
    StaticProperty {
        receiver: &'a StaticReceiver,
        property: &'a str,
    },
}

/// Returns the nested-append group a synthetic body encodes, or `None` to fall back to
/// today's lowering.
///
/// The scope gate is deliberately narrow: a plain variable base whose checker type is an indexed
/// or associative array. Property bases and static-property bases are gated after loading their
/// IR value. Other shapes keep the existing read/copy/write-back path.
pub(super) fn recognize<'a>(
    ctx: &LoweringContext<'_, '_>,
    body: &'a [Stmt],
) -> Option<NestedAppendGroup<'a>> {
    if body.len() < 3 {
        return None;
    }
    let split = body.len() - 3;
    let (prefix, triple) = body.split_at(split);

    let (temp, base, index) = match &triple[0].kind {
        StmtKind::Assign { name, value } if name.starts_with(NESTED_APPEND_TEMP_PREFIX) => {
            match &value.kind {
                ExprKind::ArrayAccess { array, index } => match &array.kind {
                    ExprKind::Variable(base) => {
                        (name.as_str(), BaseKind::Local(base.as_str()), index.as_ref())
                    }
                    ExprKind::PropertyAccess { object, property } => (
                        name.as_str(),
                        BaseKind::Property {
                            object: object.as_ref(),
                            property: property.as_str(),
                        },
                        index.as_ref(),
                    ),
                    ExprKind::StaticPropertyAccess { receiver, property } => (
                        name.as_str(),
                        BaseKind::StaticProperty {
                            receiver,
                            property: property.as_str(),
                        },
                        index.as_ref(),
                    ),
                    _ => return None,
                },
                _ => return None,
            }
        }
        _ => return None,
    };

    match &triple[1].kind {
        StmtKind::ArrayPush { array, .. } if array == temp => {}
        _ => return None,
    }

    // The write-back must target the SAME container the read came from, and hand back the very
    // temporary the push mutated. Both were built by the parser from one stabilized target, so
    // matching the shape and the names is enough — the `Synthetic` wrapper and the reserved temp
    // prefix already prove the provenance.
    match (&triple[2].kind, &base) {
        (StmtKind::ArrayAssign { array, value, .. }, BaseKind::Local(base_name))
            if array == base_name =>
        {
            match &value.kind {
                ExprKind::Variable(name) if name == temp => {}
                _ => return None,
            }
        }
        (
            StmtKind::PropertyArrayAssign {
                property, value, ..
            },
            BaseKind::Property {
                property: base_property,
                ..
            },
        ) if property == base_property => match &value.kind {
            ExprKind::Variable(name) if name == temp => {}
            _ => return None,
        },
        (
            StmtKind::StaticPropertyArrayAssign {
                property, value, ..
            },
            BaseKind::StaticProperty {
                property: base_property,
                ..
            },
        ) if property == base_property => match &value.kind {
            ExprKind::Variable(name) if name == temp => {}
            _ => return None,
        },
        _ => return None,
    }

    // A local container must be an indexed- or associative-array local the checker knows about;
    // anything else falls open to ordinary lowering. A property container is gated at lowering
    // time instead, on the IR type of the loaded property.
    if let BaseKind::Local(name) = base {
        let ty = ctx.local_type(name);
        let supported = matches!(&ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            || matches!(&ty, PhpType::Object(class) if class.eq_ignore_ascii_case("WeakMap"));
        if !ctx.has_local_slot(name)
            || !supported
        {
            return None;
        }
    }

    Some(NestedAppendGroup {
        prefix,
        read: &triple[0],
        push: &triple[1],
        write_back: &triple[2],
        base,
        index,
    })
}

/// Fuses a nested append so writable arrays and rejected scalar roots keep operand order.
pub(super) fn try_lower_array_root(
    ctx: &mut LoweringContext<'_, '_>, body: &[Stmt], span: Span,
) -> bool {
    if body.len() < 3 { return false; }
    let (prefix, triple) = body.split_at(body.len() - 3);
    let StmtKind::Assign { name: temp, value: target } = &triple[0].kind else { return false; };
    if !temp.starts_with(NESTED_APPEND_TEMP_PREFIX) { return false; }
    let ExprKind::ArrayAccess { array, .. } = &target.kind else { return false; };
    let StmtKind::ArrayPush { array: pushed, value } = &triple[1].kind else { return false; };
    let (stored, matches_target) = match &triple[2].kind {
        StmtKind::NestedArrayAssign { target: written, value } => (value, written == target),
        StmtKind::ArrayAssign { array: written, index, value } => (value, matches!(
            &array.kind, ExprKind::Variable(name) if name == written
        ) && matches!(&target.kind, ExprKind::ArrayAccess { index: read, .. } if read.as_ref() == index)),
        StmtKind::StaticPropertyArrayAssign { receiver, property, index, value } => (value, matches!(
            &array.kind, ExprKind::StaticPropertyAccess { receiver: read, property: name }
                if read == receiver && name == property
        ) && matches!(&target.kind, ExprKind::ArrayAccess { index: read, .. } if read.as_ref() == index)),
        _ => return false,
    };
    if pushed != temp || !matches_target
        || !matches!(&stored.kind, ExprKind::Variable(name) if name == temp)
    { return false; }
    let mut root = target;
    while let ExprKind::ArrayAccess { array, .. } = &root.kind { root = array; }
    let supported = match &root.kind {
        ExprKind::Variable(name) => {
            let ty = ctx.local_type(name);
            ctx.has_local_slot(name)
                && (matches!(
                    ty.codegen_repr(),
                    PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
                        | PhpType::Int | PhpType::Float | PhpType::Resource(_)
                ) || type_satisfies_array_access_for_ir(ctx, &ty))
        }
        ExprKind::StaticPropertyAccess { .. } =>
            super::nested_array_writes::nested_target_has_static_array_root(ctx, target)
                && (matches!(array.kind, ExprKind::ArrayAccess { .. })
                    || super::nested_array_writes::static_root_supports_attached_fetch(ctx, root)),
        _ => false,
    };
    // Scalar roots use this same write-context path: the fallback read/push/writeback
    // would emit a container fetch before the PHP scalar-write guard can reject them.
    if !supported { return false; }
    for stmt in prefix { super::lower_stmt(ctx, stmt); }
    super::nested_plain_writes::lower_append(ctx, target, value, span);
    true
}

/// Lowers a recognized nested append: vivify if missing, then read, detach, push in place,
/// write back.
///
/// Only the *vivification* is conditional. Everything after it is the very straight-line
/// sequence the parser already emits, lowered by the ordinary statement lowerings — so the
/// fused path inherits every existing decision about element typing, Mixed boxing, and the
/// hash-versus-indexed refcount asymmetry (`__rt_hash_set` *consumes* the value it stores;
/// `__rt_array_set_refcounted` *retains* it). Re-deriving any of that by hand would leak on one
/// side and double-free on the other.
///
/// The vivification writes an empty array into the slot through the same `StmtKind::ArrayAssign`
/// lowering the write-back uses, rather than assigning `[]` straight into the append temporary.
/// That is not a stylistic choice: the temporary's checker type is the container's *value* type
/// (typically `Mixed`), so assigning a bare `Array(Never)` literal into it bypasses the boxing
/// the container's storage expects. The bucket then looked fine until it outgrew its initial
/// capacity, at which point growing it read the malformed header and segfaulted.
pub(super) fn lower(ctx: &mut LoweringContext<'_, '_>, group: &NestedAppendGroup<'_>, span: Span) {
    for stmt in group.prefix {
        super::lower_stmt(ctx, stmt);
    }
    if let (StmtKind::Assign { value: target, .. }, StmtKind::ArrayPush { value, .. }) =
        (&group.read.kind, &group.push.kind)
    {
        if crate::ir_lower::expr::lower_weak_map_append(ctx, target, value, span) { return; }
    }

    if matches!(group.base, BaseKind::Property { .. }) {
        let StmtKind::ArrayPush { array, value } = &group.push.kind else { unreachable!() };
        let rhs = lower_expr(ctx, value);
        if ctx.builder.insertion_block_is_terminated() { return; }
        let mut sources = Vec::new();
        let value = super::nested_write_sources::capture_lowered(ctx, rhs, value.span, &mut sources);
        let push = Stmt::new(StmtKind::ArrayPush { array: array.clone(), value }, group.push.span);
        let staged = NestedAppendGroup { prefix: &[], read: group.read, push: &push,
            write_back: group.write_back, base: group.base, index: group.index };
        let container = load_container(ctx, &staged, span);
        lower_from_container(ctx, &staged, container, span);
        if !ctx.builder.insertion_block_is_terminated() {
            super::nested_write_sources::retire(ctx, sources, span);
        }
        return;
    }
    let container = load_container(ctx, group, span);
    lower_from_container(ctx, group, container, span);
}

/// Probes a loaded container before the shared vivify, append and writeback sequence.
fn lower_from_container(
    ctx: &mut LoweringContext<'_, '_>, group: &NestedAppendGroup<'_>, container: LoweredValue, span: Span,
) {
    if container.ir_type == IrType::Heap(IrHeapKind::Mixed)
        && matches!(group.base, BaseKind::Property { .. }) {
        boxed::lower(ctx, group, container, span);
        return;
    }
    // Load the container and probe the key. For a local this is a `LoadLocal`; for a property it is
    // an ordinary property read, which is pure and can be replayed.
    let isset_op = match container.ir_type {
        IrType::Heap(IrHeapKind::Hash) => Op::HashIsset,
        IrType::Heap(IrHeapKind::Array) => Op::ArrayIsset,
        // Anything else (a `Mixed` property, an object) is out of scope: fall open to today's
        // lowering, which is what the parser's desugar already produces. Its bucket read is
        // quiet: PHP auto-vivifies the missing bucket of `$c[$k][] = $v` without the "Undefined
        // array key" warning a plain `$tmp = $c[$k]` gives, and the miss still reads back the
        // null the push vivifies. Only the bucket fetch is quiet: a read inside `$k` warns
        // before the right-hand side runs, as in PHP.
        _ => {
            if ctx.value_is_owning_temporary(container) {
                crate::ir_lower::ownership::release_if_owned(ctx, container, Some(span));
            }
            let quiet = ctx.set_quiet_array_reads(true);
            super::lower_stmt(ctx, group.read);
            ctx.set_quiet_array_reads(quiet);
            super::lower_stmt(ctx, group.push);
            super::lower_stmt(ctx, group.write_back);
            return;
        }
    };
    let key = lower_expr(ctx, group.index);
    let present = ctx.emit_value(
        isset_op,
        vec![container.value, key.value],
        None,
        PhpType::Bool,
        isset_op.default_effects(),
        Some(span),
    );
    if matches!(group.base, BaseKind::Local(_)) || ctx.value_is_owning_temporary(container) {
        crate::ir_lower::ownership::release_if_owned(ctx, container, Some(span));
    }
    crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));

    // Snapshot the definitely-initialized locals before the split and restore them at the head of
    // the arm, exactly as `lower_if_chain` does; the vivify arm initializes nothing new, so the
    // merge simply inherits the pre-split set.
    let split_initialized = ctx.initialized_slots_snapshot();
    let vivify_block = ctx.builder.create_named_block("napp.vivify", Vec::new());
    let body_block = ctx.builder.create_named_block("napp.body", Vec::new());
    ctx.builder.terminate(crate::ir::Terminator::CondBr {
        cond: present.value,
        then_target: body_block,
        then_args: Vec::new(),
        else_target: vivify_block,
        else_args: Vec::new(),
    });

    // -- vivify: PHP creates the missing inner array; nothing else does --
    ctx.builder.position_at_end(vivify_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let vivify = vivify_stmt(group, span);
    super::lower_stmt(ctx, &vivify);
    ctx.builder.terminate(crate::ir::Terminator::Br {
        target: body_block,
        args: Vec::new(),
    });

    // -- body: the slot now certainly holds an array --
    ctx.builder.position_at_end(body_block);
    ctx.restore_initialized_slots(split_initialized);
    super::lower_stmt(ctx, group.read);

    // Hand the container slot's reference to the temporary, so the push below sees a uniquely-owned
    // bucket and mutates it in place instead of copy-on-write cloning it — O(n^2) -> O(n). This
    // cannot free the bucket: the read above already took a reference, so the count it drops is at
    // least two.
    //
    // ONLY for a local base. `Op::SlotDetach` republishes the (possibly rehashed) container pointer
    // through `source_load_local_slot`, which resolves a local slot and nothing else; on a property
    // base the new pointer would never reach the property and it would be left stale. A property
    // base therefore keeps the auto-vivification and stays quadratic.
    if let BaseKind::Local(name) = &group.base {
        let local_ty = ctx.local_type(name).codegen_repr();
        // Mixed-slot indexed locals can be runtime-promoted hashes or carry invoker markers.
        // The raw indexed SlotDetach writer cannot republish either shape safely. Preserve
        // the ordinary read/push/write-back COW path for them, including reference variadics.
        let polymorphic_indexed = matches!(&local_ty,
            PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed)
            && (ctx.is_ref_bound_local(name)
                || super::index_expr_key_type(ctx, group.index).codegen_repr() != PhpType::Int);
        if !polymorphic_indexed
            && matches!(local_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
            detach_array_bucket(ctx, group, name, span);
        }
    }

    super::lower_stmt(ctx, group.push);
    super::lower_stmt(ctx, group.write_back);
}

/// Detaches only actual arrays, preserving a selected scalar until its append error is caught.
/// Boxed buckets retain the in-place fast path without removing strings before RHS evaluation.
fn detach_array_bucket(
    ctx: &mut LoweringContext<'_, '_>, group: &NestedAppendGroup<'_>, name: &str, span: Span,
) {
    let StmtKind::Assign { name: temp, .. } = &group.read.kind else { return; };
    let bucket_ty = ctx.local_type(temp).codegen_repr();
    let merge = if bucket_ty == PhpType::Mixed {
        let bucket = ctx.load_local(temp, Some(span));
        let is_array = ctx.emit_value(
            Op::TypePredicate, vec![bucket.value],
            Some(crate::ir::Immediate::TypePredicate(crate::ir::PhpTypePredicate::Array)),
            PhpType::Bool, Op::TypePredicate.default_effects(), Some(span),
        );
        let detach = ctx.builder.create_named_block("napp.detach", Vec::new());
        let append = ctx.builder.create_named_block("napp.append", Vec::new());
        ctx.builder.terminate(crate::ir::Terminator::CondBr {
            cond: is_array.value, then_target: detach, then_args: Vec::new(),
            else_target: append, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(detach);
        Some(append)
    } else if matches!(bucket_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        None
    } else {
        return;
    };
    // Vivification can republish the container; reload it and the replayable or hoisted key.
    let container = ctx.load_local(name, Some(span));
    let key = lower_expr(ctx, group.index);
    ctx.emit_void(
        Op::SlotDetach, vec![container.value, key.value], None,
        Op::SlotDetach.default_effects(), Some(span),
    );
    if let Some(append) = merge {
        ctx.builder.terminate(crate::ir::Terminator::Br { target: append, args: Vec::new() });
        ctx.builder.position_at_end(append);
    }
}

/// Loads the nested append's outer container as a value.
fn load_container(
    ctx: &mut LoweringContext<'_, '_>,
    group: &NestedAppendGroup<'_>,
    span: Span,
) -> LoweredValue {
    match &group.base {
        BaseKind::Local(name) => ctx.load_local(name, Some(span)),
        BaseKind::Property { object, property } => {
            let access = Expr::new(
                ExprKind::PropertyAccess {
                    object: Box::new((*object).clone()),
                    property: (*property).to_string(),
                },
                span,
            );
            crate::ir_lower::expr::lower_nested_assignment_property_source(
                ctx, object, property, &access, super::PropertyDimensionFetchMode::Write,
            )
        }
        BaseKind::StaticProperty { receiver, property } => {
            let access = Expr::new(
                ExprKind::StaticPropertyAccess {
                    receiver: (*receiver).clone(),
                    property: (*property).to_string(),
                },
                span,
            );
            lower_expr(ctx, &access)
        }
    }
}

/// Builds the statement that auto-vivifies the missing inner array.
///
/// It writes an empty array into the container through the SAME write-back lowering the group's own
/// write-back uses. That is not a stylistic choice: the append temporary's checker type is the
/// container's VALUE type (typically `Mixed`), so assigning a bare `Array(Never)` literal straight
/// into it would bypass the boxing the container's storage expects. The bucket then looked fine
/// until it outgrew its initial capacity, at which point growing it read a malformed header and
/// segfaulted.
fn vivify_stmt(group: &NestedAppendGroup<'_>, span: Span) -> Stmt {
    let empty = Expr::new(ExprKind::ArrayLiteral(Vec::new()), span);
    let kind = match &group.base {
        BaseKind::Local(name) => StmtKind::ArrayAssign {
            array: (*name).to_string(),
            index: group.index.clone(),
            value: empty,
        },
        BaseKind::Property { object, property } => StmtKind::PropertyArrayAssign {
            object: Box::new((*object).clone()),
            property: (*property).to_string(),
            index: group.index.clone(),
            value: empty,
        },
        BaseKind::StaticProperty { receiver, property } => StmtKind::StaticPropertyArrayAssign {
            receiver: (*receiver).clone(),
            property: (*property).to_string(),
            index: group.index.clone(),
            value: empty,
        },
    };
    Stmt::new(kind, span)
}

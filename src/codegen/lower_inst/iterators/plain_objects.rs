//! Purpose:
//! Turns a by-value `foreach` over an object that is not `Traversable` into iteration over
//! the properties visible from the loop's scope, as PHP does.
//!
//! Called from:
//! - `super::initialize_dynamic_mixed_iterator()` when the unboxed source is an object.
//!
//! Key details:
//! - The class is only known at run time, so the test is made on the receiver's class id:
//!   `Generator`, `Iterator` and `IteratorAggregate` keep the protocol path.
//! - PHP reads each property when its turn arrives, so a plain-object walk is re-aimed at the
//!   live object before every step. One state word holds the object and the next one says how
//!   the walk reads it.
//! - `stdClass` has only dynamic properties: the loop walks the object's own property table,
//!   reloaded on each step because growth replaces it, so a step stays O(1).
//! - Every other object is projected with `__rt_object_to_hash` again on each step. The boxed
//!   hash is owned by the `IterStart` owner slot, so the loop's ordinary exit, `break`,
//!   `return` and unwind paths release it.
//! - After each step the projection keeps only the current value, so it never delays the
//!   destructor of a property the body unsets.
//! - The cursor is rebuilt from key identity: after the key just yielded when it survived,
//!   otherwise from the owned successor anchors by-reference walks also use.

use super::*;
use crate::codegen::emit_box_current_owned_value_as_mixed;

/// Walk kind of an object projected into a fresh hash before each step.
const WALKS_PROJECTION: i64 = 1;
/// Walk kind of a `stdClass` whose own dynamic property table is walked in place.
const WALKS_DYNAMIC_TABLE: i64 = 2;
/// Payload offset of the dynamic property table of an object with no declared properties.
const STDCLASS_TABLE_OFFSET: usize = 8;

/// Branches on the runtime class of the object in the iterator source word. A plain object
/// replaces the source with its property hash and jumps to `done`; a `Traversable` falls
/// through with the source word unchanged.
pub(super) fn emit_plain_object_projection(
    ctx: &mut FunctionContext<'_>,
    offset: usize,
    owner: Option<LocalSlotId>,
    done: &str,
) -> Result<()> {
    let Some(owner) = owner else { return Ok(()) };
    let traversable = ctx.next_label("iter_start_traversable");
    emit_branch_if_traversable(ctx, offset, &traversable);

    // -- remember the object so every step reads it again --
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_OBJECT_OFFSET_DELTA);
    emit_clear_successor_keys(ctx, offset);
    store_iterator_cursor(ctx, offset, 0);

    let project = ctx.next_label("iter_start_project_object");
    if let Some(class_id) = stdclass_id(ctx) {
        emit_branch_unless_class(ctx, offset, class_id, &project);
        emit_branch_if_eval_object(ctx, offset, &project);
        abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::secondary_scratch_reg(ctx.emitter),
            WALKS_DYNAMIC_TABLE,
        );
        abi::store_at_offset(
            ctx.emitter,
            abi::secondary_scratch_reg(ctx.emitter),
            offset - ITER_PLAIN_KIND_OFFSET_DELTA,
        );
        emit_load_dynamic_table(ctx, offset);
        abi::emit_jump(ctx.emitter, done);
    }

    ctx.emitter.label(&project);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, WALKS_PROJECTION);
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_KIND_OFFSET_DELTA);
    emit_project_object(ctx, offset)?;
    let owner_offset = ctx.local_offset(owner)?;
    abi::store_at_offset(ctx.emitter, result_reg, owner_offset);
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, MIXED_CELL_PAYLOAD_LOW_OFFSET);
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
    abi::emit_jump(ctx.emitter, done);

    ctx.emitter.label(&traversable);
    Ok(())
}

/// Sends an object of an `eval()` class, carried by a `stdClass`, to the projection so the walk
/// sees only its visible properties.
fn emit_branch_if_eval_object(ctx: &mut FunctionContext<'_>, offset: usize, project: &str) {
    let object = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::load_at_offset(ctx.emitter, object, offset - ITER_PLAIN_OBJECT_OFFSET_DELTA);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), 0);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), -1);
    abi::emit_call_label(ctx.emitter, "__rt_eval_object_view");
    let compiled = ctx.next_label("iter_start_compiled_object");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &compiled);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_jump(ctx.emitter, project);
    ctx.emitter.label(&compiled);
}

/// Projects the walked object into a boxed hash of the properties visible from this scope,
/// leaving the owned box in the integer result register.
fn emit_project_object(ctx: &mut FunctionContext<'_>, offset: usize) -> Result<()> {
    let scope = crate::codegen::lower_inst::builtins::types::lexical_object_vars_scope_class_id(ctx);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_OBJECT_OFFSET_DELTA);
    // `__rt_object_to_hash` takes (object, cast mode, scope) in (x0, x1, x2) / (rax, rdx, rcx).
    let (mode_reg, scope_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdx", "rcx"),
    };
    abi::emit_load_int_immediate(ctx.emitter, mode_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, scope_reg, scope);
    abi::emit_call_label(ctx.emitter, "__rt_object_to_hash");
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        },
    );
    Ok(())
}

/// Returns the class id of `stdClass`, whose properties all live in its dynamic table.
fn stdclass_id(ctx: &FunctionContext<'_>) -> Option<i64> {
    ctx.module.class_infos.get("stdClass").map(|info| info.class_id as i64)
}

/// Branches to `other` when the source object is not an instance of exactly `class_id`.
fn emit_branch_unless_class(
    ctx: &mut FunctionContext<'_>,
    offset: usize,
    class_id: i64,
    other: &str,
) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x10, [x0]");                           // load the receiver class id
            abi::emit_load_int_immediate(ctx.emitter, "x11", class_id);
            ctx.emitter.instruction("cmp x10, x11");                            // is the receiver exactly this class?
            ctx.emitter.instruction(&format!("b.ne {other}"));                  // other classes are projected
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // load the receiver class id
            abi::emit_load_int_immediate(ctx.emitter, "r11", class_id);
            ctx.emitter.instruction("cmp r10, r11");                            // is the receiver exactly this class?
            ctx.emitter.instruction(&format!("jne {other}"));                   // other classes are projected
        }
    }
}

/// Publishes the walked object's current dynamic property table as the iterator source.
fn emit_load_dynamic_table(ctx: &mut FunctionContext<'_>, offset: usize) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_OBJECT_OFFSET_DELTA);
    // `stdClass` declares no properties, so its table follows the class id.
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, STDCLASS_TABLE_OFFSET);
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
}

/// Advances a plain-object walk after re-aiming it at the object's current properties, and
/// jumps to `done` with the availability flag. Any other source falls through.
pub(super) fn emit_plain_object_next(
    ctx: &mut FunctionContext<'_>,
    offset: usize,
    owner: Option<LocalSlotId>,
    done: &str,
) -> Result<()> {
    let Some(owner) = owner else { return Ok(()) };
    let other = ctx.next_label("iter_next_not_plain_object");
    let advance = ctx.next_label("iter_next_plain_advance");
    let projection = ctx.next_label("iter_next_plain_projection");
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_OBJECT_OFFSET_DELTA);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &other);
    // -- the first step reads what `IterStart` just published --
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_CURSOR_OFFSET_DELTA);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &advance);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_KIND_OFFSET_DELTA);
    emit_branch_if_result_equals(ctx, WALKS_PROJECTION, &projection);

    emit_load_dynamic_table(ctx, offset);
    emit_validate_hash_cursor_anchor(ctx, offset);
    abi::emit_jump(ctx.emitter, &advance);

    ctx.emitter.label(&projection);
    emit_reproject(ctx, offset, owner)?;

    ctx.emitter.label(&advance);
    emit_release_successor_keys(ctx, offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_hash_iter_next_aarch64(ctx, offset, true),
        Arch::X86_64 => lower_hash_iter_next_x86_64(ctx, offset, true),
    }
    emit_drop_unvisited_values(ctx, offset);
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&other);
    Ok(())
}

/// After a step over a projection, releases every value but the current one, so the copy does
/// not delay the destructor of a property the body unsets. Keeps the availability flag.
fn emit_drop_unvisited_values(ctx: &mut FunctionContext<'_>, offset: usize) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_PLAIN_KIND_OFFSET_DELTA);
    // A `stdClass` walks its own table, which holds no copies.
    let own_table = ctx.next_label("iter_next_plain_own_table");
    emit_branch_if_result_equals(ctx, WALKS_DYNAMIC_TABLE, &own_table);
    emit_load_current_key_arguments(ctx, offset);
    abi::emit_call_label(ctx.emitter, "__rt_hash_keep_one_value");
    ctx.emitter.label(&own_table);
    abi::emit_pop_reg(ctx.emitter, result_reg);
}

/// Replaces the walked projection with a fresh one and moves the cursor to the entry that
/// follows, in the new hash, the key the loop just visited.
fn emit_reproject(ctx: &mut FunctionContext<'_>, offset: usize, owner: LocalSlotId) -> Result<()> {
    let removed = ctx.next_label("iter_next_plain_key_removed");
    let publish = ctx.next_label("iter_next_plain_publish");
    let result_reg = abi::int_result_reg(ctx.emitter);
    emit_project_object(ctx, offset)?;
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, MIXED_CELL_PAYLOAD_LOW_OFFSET);
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);

    // -- the old projection still owns the current key bytes, so probe before releasing it --
    emit_load_current_key_arguments(ctx, offset);
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &removed);
    emit_load_current_key_arguments(ctx, offset);
    abi::emit_call_label(ctx.emitter, "__rt_hash_iter_resync_successor");
    abi::store_at_offset(ctx.emitter, result_reg, offset - ITER_CURSOR_OFFSET_DELTA);
    abi::emit_jump(ctx.emitter, &publish);
    ctx.emitter.label(&removed);
    emit_validate_hash_cursor_anchor(ctx, offset);

    ctx.emitter.label(&publish);
    let owner_offset = ctx.local_offset(owner)?;
    abi::load_at_offset(ctx.emitter, result_reg, owner_offset);
    abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::store_at_offset(ctx.emitter, result_reg, owner_offset);
    Ok(())
}

/// Loads `(hash, key low, key high)` for a probe of the current source with the current key.
fn emit_load_current_key_arguments(ctx: &mut FunctionContext<'_>, offset: usize) {
    for (index, delta) in [
        ITER_SOURCE_OFFSET_DELTA,
        ITER_KEY_LO_OFFSET_DELTA,
        ITER_KEY_HI_OFFSET_DELTA,
    ]
    .into_iter()
    .enumerate()
    {
        let register = abi::int_arg_reg_name(ctx.emitter.target, index);
        abi::load_at_offset(ctx.emitter, register, offset - delta);
    }
}

/// Branches to `label` when the integer result register holds `value`.
fn emit_branch_if_result_equals(ctx: &mut FunctionContext<'_>, value: i64, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{value}"));              // compare the walk kind
            ctx.emitter.instruction(&format!("b.eq {label}"));                  // take the matching walk
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {value}"));              // compare the walk kind
            ctx.emitter.instruction(&format!("je {label}"));                    // take the matching walk
        }
    }
}

/// Jumps to `traversable` when the source object is a `Generator`, an `Iterator` or an
/// `IteratorAggregate`.
fn emit_branch_if_traversable(ctx: &mut FunctionContext<'_>, offset: usize, traversable: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let aarch64 = ctx.emitter.target.arch == Arch::AArch64;
    abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
    if aarch64 {
        ctx.emitter.instruction("ldr x10, [x0]");                               // load the receiver class id
        abi::emit_load_symbol_to_reg(ctx.emitter, "x11", "_generator_class_id", 0);
        ctx.emitter.instruction("cmp x10, x11");                                // is the receiver a Generator?
        ctx.emitter.instruction(&format!("b.eq {traversable}"));                // generators keep the iterator protocol
    } else {
        ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                    // load the receiver class id
        abi::emit_load_symbol_to_reg(ctx.emitter, "r11", "_generator_class_id", 0);
        ctx.emitter.instruction("cmp r10, r11");                                // is the receiver a Generator?
        ctx.emitter.instruction(&format!("je {traversable}"));                  // generators keep the iterator protocol
    }
    for interface in ["Iterator", "IteratorAggregate"] {
        let Some(info) = ctx.module.interface_infos.get(interface) else { continue };
        let interface_id = info.interface_id as i64;
        abi::load_at_offset(ctx.emitter, result_reg, offset - ITER_SOURCE_OFFSET_DELTA);
        if aarch64 {
            ctx.emitter.instruction("ldr x0, [x0]");                            // pass the receiver class id to the interface check
            abi::emit_load_int_immediate(ctx.emitter, "x1", interface_id);
            abi::emit_load_int_immediate(ctx.emitter, "x2", 1);                 // request interface matching
            abi::emit_call_label(ctx.emitter, "__rt_class_implements_interface");
            ctx.emitter.instruction(&format!("cbnz x0, {traversable}"));        // implementers keep the iterator protocol
        } else {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rax]");                // pass the receiver class id to the interface check
            abi::emit_load_int_immediate(ctx.emitter, "rsi", interface_id);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", 1);                // request interface matching
            abi::emit_call_label(ctx.emitter, "__rt_class_implements_interface");
            ctx.emitter.instruction("test rax, rax");                           // does the class implement the interface?
            ctx.emitter.instruction(&format!("jnz {traversable}"));             // implementers keep the iterator protocol
        }
    }
}

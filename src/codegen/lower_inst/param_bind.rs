//! Purpose:
//! Binds one boxed argument to a declared nullable, union, class, `array`, `iterable`,
//! `callable` or `object` parameter type at run time, with PHP's acceptance and conversions.
//!
//! Called from:
//! - `scalar_param_guard::lower_scalar_param_guard()`, for a direct call's boxed argument.
//! - `runtime_wrappers::invoker_scalar_guards()`, which prepares the tables descriptor
//!   invokers pass when they bind the arguments of a call through a callable.
//!
//! Key details:
//! - One module routine serves every parameter of both call forms; a data table built from
//!   `types::param_binding::ParamBindSpec` tells it what the declaration accepts.
//! - The cell is borrowed. An accepted value comes back as an OWNED cell: the same one with one
//!   more reference, or a fresh one holding the converted scalar. A refusal returns the
//!   borrowed cell unchanged and leaves the `TypeError` to the caller, which knows the message.
//! - Coercion follows php-src's union order: int, float, string, bool. A string bound to a
//!   type naming both int and float takes the one its numeric form denotes.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::codegen::Result;
use crate::codegen_support::data_section::DataWord;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::{
    emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    emit_box_runtime_payload_as_mixed,
};
use crate::ir::{Instruction, ValueId};
use crate::types::param_binding::{
    ParamBindSpec, BIND_BOOL, BIND_CALLABLE, BIND_FALSE, BIND_FLOAT, BIND_INT, BIND_STRING,
    PARAM_POSITION_MARK,
};
use crate::types::PhpType;

use super::scalar_param_guard as scalar;

mod callable_scope;

/// Label of the module routine that binds one boxed argument.
///
/// Contract: the borrowed cell in the integer result register, the table [`bind_table`] built in
/// the second integer argument register and the caller's strictness (0 or 1) in the third. On
/// return the bound cell is in the integer result register and the status register
/// ([`scalar::invoker_numeric_status_reg`]) is 0, or 1 with the borrowed cell for a refusal.
pub(in crate::codegen) const BIND_PARAM_HELPER: &str = "__elephc_bind_param";

/// Bytes of one class record in a binding table: id, kind, name pointer, name length.
const CLASS_RECORD: i64 = 32;
/// Byte offset of the first class record: tags, flags, the class count and the address of the
/// callee scope's methods precede it.
const CLASS_RECORDS: usize = 32;
/// Metadata kind of a class the module does not declare; only the eval bridge can match it.
const UNKNOWN_CLASS: i64 = -1;

const FRAME: usize = 128;
const CELL: usize = 8;
const TABLE: usize = 16;
const STRICT: usize = 24;
const TAG: usize = 32;
const LOW: usize = 40;
const HIGH: usize = 48;
const CLASS: usize = 56;
const REMAINING: usize = 64;
const NAME: usize = 72;
const NAME_LEN: usize = 80;
const RECEIVER: usize = 88;

/// Builds (or reuses) the data table describing what one declared type accepts.
pub(super) fn bind_table(ctx: &mut FunctionContext<'_>, spec: &ParamBindSpec) -> String {
    let mut words = vec![
        DataWord::U64(u64::from(spec.tags)),
        DataWord::U64(u64::from(spec.flags)),
        DataWord::U64(spec.classes.len() as u64),
        callable_scope::scope_methods_word(ctx, spec),
    ];
    for class in &spec.classes {
        let (id, kind) = super::objects::classify_named_target(ctx, class).unwrap_or((0, UNKNOWN_CLASS));
        let (name, len) = ctx.data.add_string(class.as_bytes());
        words.extend([
            DataWord::U64(id),
            DataWord::U64(kind as u64),
            DataWord::Symbol(name),
            DataWord::U64(len as u64),
        ]);
    }
    ctx.data.add_words(words)
}

/// One way a direct call's argument binds: the named method's declaration, or that of a
/// receiver class whose override declares or names the parameter differently.
pub(super) struct BindVariant {
    /// What the declaration accepts, or `None` for an override that takes any value.
    pub(super) spec: Option<ParamBindSpec>,
    /// The refusal message up to the given value's type name. With a run-time position it is
    /// the part before the position, `PARAM_POSITION_MARK`, and the part after it.
    pub(super) prefix: String,
    /// The instruction carrying the site the precision deprecation reports.
    pub(super) inst: Instruction,
}

/// Lowers a direct call's binding guard: selects the variant the receiver's class binds, calls
/// the shared routine, throws PHP's `TypeError` for a refusal out of line, and stores the owned
/// bound cell as the instruction's result.
///
/// `select` emits the dispatch and returns one label per variant after the first, which it
/// falls through to. `position` is the argument number a variadic element's message prints.
pub(super) fn lower_param_bind_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: ValueId,
    variants: &[BindVariant],
    select: impl FnOnce(&mut FunctionContext<'_>) -> Result<Vec<String>>,
    strict: bool,
    suffix: &str,
    position: Option<ValueId>,
    releases: &[ValueId],
) -> Result<()> {
    emit_bind_param_helper(ctx);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let bound = ctx.next_label("param_bind_done");
    // -- a conversion can throw (a deprecation handler, `__toString()`): root the operands --
    scalar::emit_link_operand_owners(ctx, releases)?;
    let labels = select(ctx)?;
    let mut refusals = Vec::new();
    let mut boxed_here = false;
    for (index, variant) in variants.iter().enumerate() {
        if index > 0 {
            ctx.emitter.label(&labels[index - 1]);
        }
        // The precision deprecation of a lossy float bound to int reports this span.
        super::core_builtins::publish_diagnostic_site(ctx, &variant.inst);
        let loaded = ctx.load_value_to_result(value)?.codegen_repr();
        boxed_here = !matches!(loaded, PhpType::Mixed | PhpType::Union(_));
        if boxed_here {
            emit_box_current_value_as_mixed(ctx.emitter, &loaded);
        }
        let Some(spec) = &variant.spec else {
            // -- the selected override accepts any value: the callee gets its own reference --
            if !boxed_here {
                abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            }
            abi::emit_jump(ctx.emitter, &bound);
            continue;
        };
        if boxed_here {
            abi::emit_push_reg(ctx.emitter, result);
        }
        let table = bind_table(ctx, spec);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &table);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), i64::from(strict));
        abi::emit_call_label(ctx.emitter, BIND_PARAM_HELPER);
        let refuse = ctx.next_label("param_bind_refuse");
        emit_branch_if_refused(ctx.emitter, &refuse);
        if boxed_here {
            // -- constant folding left a raw operand: its temporary box ends with the check --
            release_pushed_box(ctx.emitter);
        }
        if variants.len() > 1 {
            abi::emit_jump(ctx.emitter, &bound);
        }
        refusals.push((refuse, variant.prefix.clone()));
    }
    ctx.emitter.label(&bound);
    scalar::emit_unlink_operand_owners(ctx, releases.len());
    super::store_if_result(ctx, inst)?;
    ctx.emit_cold_path(|ctx| {
        for (refuse, prefix) in &refusals {
            ctx.emitter.label(refuse);
            let null = ctx.next_label("param_bind_null");
            scalar::emit_rejected_cell_type_name(ctx, &null);
            if boxed_here {
                // -- the name is a static word or a class-table name: the box can go first --
                let (ptr, len) = abi::string_result_regs(ctx.emitter);
                abi::emit_push_reg_pair(ctx.emitter, ptr, len);
                abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
                abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
                abi::emit_pop_reg_pair(ctx.emitter, ptr, len);
                abi::emit_release_temporary_stack(ctx.emitter, 16);
            }
            scalar::emit_unlink_operand_owners(ctx, releases.len());
            let mut prefix = prefix.as_str();
            if let (Some(position), Some((head, tail))) = (position, prefix.split_once(PARAM_POSITION_MARK)) {
                emit_prepend_position(ctx, position, tail)?;
                prefix = head;
            }
            scalar::emit_throw_with_name(ctx, prefix, suffix, releases, false)?;
        }
        Ok(())
    })
}

/// Turns the type name in the string result registers into `<position><tail><name>`.
fn emit_prepend_position(ctx: &mut FunctionContext<'_>, position: ValueId, tail: &str) -> Result<()> {
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    let (right_ptr, right_len) = super::runtime_class_messages::concat_right_operand_regs(ctx.emitter);
    // -- message tail: the declared type, then the value's type name --
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);
    ctx.load_value_to_result(position)?;
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    super::enums::emit_concat_current_string_with_static_suffix(ctx, tail);
    abi::emit_pop_reg_pair(ctx.emitter, right_ptr, right_len);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    Ok(())
}

/// Branches to `refuse` when the routine that just returned refused its argument.
pub(in crate::codegen) fn emit_branch_if_refused(emitter: &mut Emitter, refuse: &str) {
    let status = scalar::invoker_numeric_status_reg(emitter.target.arch);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz {status}, 1f"));                  // status zero carries the bound cell
            emitter.instruction(&format!("b {refuse}"));                        // the declared type refuses the argument
            emitter.label("1");
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {status}, {status}"));           // status zero carries the bound cell
            emitter.instruction(&format!("jnz {refuse}"));                      // the declared type refuses the argument
        }
    }
}

/// Releases the box on top of the temporary stack, keeping the integer result register.
fn release_pushed_box(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, result);
    abi::emit_load_temporary_stack_slot(emitter, result, 16);
    abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
    abi::emit_pop_reg(emitter, result);
    abi::emit_release_temporary_stack(emitter, 16);
}

/// Emits [`BIND_PARAM_HELPER`] once per module, with the numeric conversions it calls.
pub(in crate::codegen) fn emit_bind_param_helper(ctx: &mut FunctionContext<'_>) {
    if ctx.shared.bind_param_helper {
        return;
    }
    ctx.shared.bind_param_helper = true;
    scalar::emit_invoker_numeric_param_helpers(ctx);
    let accept = ctx.next_label("bind_param_accept");
    let boxed = ctx.next_label("bind_param_boxed");
    let refuse = ctx.next_label("bind_param_refuse");
    let done = ctx.next_label("bind_param_done");
    let scope = ctx.emitter.begin_out_of_line();
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let status = scalar::invoker_numeric_status_reg(target.arch);
    ctx.emitter.blank();
    ctx.emitter.comment("declared parameter type binding");
    ctx.emitter.raw(".align 2");
    ctx.emitter.label_global(BIND_PARAM_HELPER);
    abi::emit_frame_prologue(ctx.emitter, FRAME);
    abi::store_at_offset(ctx.emitter, result, CELL);
    abi::store_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 1), TABLE);
    abi::store_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 2), STRICT);
    // -- a value of a declared type binds unchanged --
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let (low, high) = match target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rdx"),
    };
    abi::store_at_offset(ctx.emitter, result, TAG);
    abi::store_at_offset(ctx.emitter, low, LOW);
    abi::store_at_offset(ctx.emitter, high, HIGH);
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, scratch, TABLE);
    abi::emit_load_from_address(ctx.emitter, scratch, scratch, 0);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("lsr {scratch}, {scratch}, x0"));  // select the accepted-tags bit of the value's tag
            ctx.emitter.instruction(&format!("tbnz {scratch}, #0, {accept}"));  // the declaration names this tag
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("bt {scratch}, rax"));             // test the accepted-tags bit of the value's tag
            ctx.emitter.instruction(&format!("jc {accept}"));                   // the declaration names this tag
        }
    }
    emit_false_member(ctx, &accept);
    emit_class_members(ctx, &accept);
    emit_callable_member(ctx, &accept);
    emit_strict_members(ctx, &boxed, &refuse);
    emit_weak_numeric_members(ctx, &boxed, &refuse);
    emit_weak_string_member(ctx, &boxed);
    emit_weak_bool_member(ctx, &boxed);

    // -- refused: hand the borrowed cell back for the message --
    ctx.emitter.label(&refuse);
    abi::load_at_offset(ctx.emitter, result, CELL);
    abi::emit_load_int_immediate(ctx.emitter, status, 1);
    abi::emit_jump(ctx.emitter, &done);
    // -- accepted unchanged: the caller receives its own reference --
    ctx.emitter.label(&accept);
    abi::load_at_offset(ctx.emitter, result, CELL);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(&boxed);
    abi::emit_load_int_immediate(ctx.emitter, status, 0);
    ctx.emitter.label(&done);
    abi::emit_frame_restore(ctx.emitter, FRAME);
    abi::emit_return(ctx.emitter);
    ctx.emitter.end_out_of_line(scope);
}

/// Branches to `skip` unless the table's flags name one of `flags`.
fn emit_unless_flag(ctx: &mut FunctionContext<'_>, flags: u32, skip: &str) {
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, scratch, TABLE);
    abi::emit_load_from_address(ctx.emitter, scratch, scratch, 8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("tst {scratch}, #{flags}"));       // does the declaration name this member?
            ctx.emitter.instruction(&format!("b.eq {skip}"));                   // try the next member otherwise
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {scratch}, {flags}"));       // does the declaration name this member?
            ctx.emitter.instruction(&format!("jz {skip}"));                     // try the next member otherwise
        }
    }
}

/// Compares the saved value tag with `tag` and branches to `label` on equality, or on
/// inequality when `equal` is false.
fn emit_tag_branch(ctx: &mut FunctionContext<'_>, tag: i64, equal: bool, label: &str) {
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, scratch, TAG);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let condition = if equal { "eq" } else { "ne" };
            ctx.emitter.instruction(&format!("cmp {scratch}, #{tag}"));         // compare the argument's runtime tag
            ctx.emitter.instruction(&format!("b.{condition} {label}"));         // select the path for this kind of value
        }
        Arch::X86_64 => {
            let jump = if equal { "je" } else { "jne" };
            ctx.emitter.instruction(&format!("cmp {scratch}, {tag}"));          // compare the argument's runtime tag
            ctx.emitter.instruction(&format!("{jump} {label}"));                // select the path for this kind of value
        }
    }
}

/// Branches to `skip` when the saved tag is above `last`: with 3, every non-scalar.
fn emit_tag_above_branch(ctx: &mut FunctionContext<'_>, last: i64, skip: &str) {
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, scratch, TAG);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {scratch}, #{last}"));        // tags 0..3 are int, string, float and bool
            ctx.emitter.instruction(&format!("b.hi {skip}"));                   // no other value converts here
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {scratch}, {last}"));         // tags 0..3 are int, string, float and bool
            ctx.emitter.instruction(&format!("ja {skip}"));                     // no other value converts here
        }
    }
}

/// Accepts the value `false` for a declaration naming that literal.
fn emit_false_member(ctx: &mut FunctionContext<'_>, accept: &str) {
    let skip = ctx.next_label("bind_param_not_false");
    // -- the literal false: a boolean whose payload is zero --
    emit_unless_flag(ctx, BIND_FALSE, &skip);
    emit_tag_branch(ctx, 3, false, &skip);
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), LOW);
    abi::emit_branch_if_int_result_zero(ctx.emitter, accept);
    ctx.emitter.label(&skip);
}

/// Accepts an object that is an instance of one of the declared classes or interfaces.
fn emit_class_members(ctx: &mut FunctionContext<'_>, accept: &str) {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    let counter = abi::secondary_scratch_reg(ctx.emitter);
    let next = ctx.next_label("bind_param_class");
    let advance = ctx.next_label("bind_param_class_next");
    let bridge = ctx.next_label("bind_param_class_eval");
    let skip = ctx.next_label("bind_param_no_class");
    // -- an object: test each declared class record in turn --
    emit_tag_branch(ctx, 6, false, &skip);
    abi::load_at_offset(ctx.emitter, scratch, TABLE);
    abi::emit_load_from_address(ctx.emitter, counter, scratch, 16);
    abi::store_at_offset(ctx.emitter, counter, REMAINING);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("add {scratch}, {scratch}, #{CLASS_RECORDS}")); // address the first class record
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("add {scratch}, {CLASS_RECORDS}")); // address the first class record
        }
    }
    abi::store_at_offset(ctx.emitter, scratch, CLASS);
    ctx.emitter.label(&next);
    abi::load_at_offset(ctx.emitter, result, REMAINING);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &skip);
    // -- a class of this module: its metadata answers --
    abi::load_at_offset(ctx.emitter, scratch, CLASS);
    abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 1), scratch, 0);
    abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 2), scratch, 8);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("tbnz x2, #63, {bridge}"));        // a negative kind marks a class this module lacks
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rdx, rdx");                           // a negative kind marks a class this module lacks
            ctx.emitter.instruction(&format!("js {bridge}"));                   // only the eval bridge can know that class
        }
    }
    abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 0), CELL);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_instanceof");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, accept);
    ctx.emitter.label(&bridge);
    if ctx.module.required_runtime_features.eval_bridge {
        // -- an eval()-declared class backs its objects with stdClass: ask the bridge by name --
        abi::load_at_offset(ctx.emitter, scratch, CLASS);
        abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 2), scratch, 16);
        abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 3), scratch, 24);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 0), 0);
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 1), CELL);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 4), 0);
        abi::emit_call_label(ctx.emitter, &target.extern_symbol("__elephc_eval_object_is_a"));
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, accept);
    }
    ctx.emitter.label(&advance);
    abi::load_at_offset(ctx.emitter, scratch, CLASS);
    abi::load_at_offset(ctx.emitter, counter, REMAINING);
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("add {scratch}, {scratch}, #{CLASS_RECORD}")); // address the next class record
            ctx.emitter.instruction(&format!("sub {counter}, {counter}, #1"));  // one declared class fewer to test
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("add {scratch}, {CLASS_RECORD}")); // address the next class record
            ctx.emitter.instruction(&format!("sub {counter}, 1"));              // one declared class fewer to test
        }
    }
    abi::store_at_offset(ctx.emitter, scratch, CLASS);
    abi::store_at_offset(ctx.emitter, counter, REMAINING);
    abi::emit_jump(ctx.emitter, &next);
    ctx.emitter.label(&skip);
}

/// Accepts a callable value for a declaration naming `callable`.
///
/// PHP asks from the callee's scope. A value the public lookup refuses binds here when it names
/// a non-public method that scope can call; the callee's entry check then has the last word.
/// A value this refuses goes on to the scalar members.
fn emit_callable_member(ctx: &mut FunctionContext<'_>, accept: &str) {
    let skip = ctx.next_label("bind_param_not_callable");
    let lookup = ctx.next_label("bind_param_callable_lookup");
    emit_unless_flag(ctx, BIND_CALLABLE, &skip);
    // -- only a string, an array or an object can be callable (a Closure has its own tag) --
    for tag in [1, 4, 5, 6] {
        emit_tag_branch(ctx, tag, true, &lookup);
    }
    abi::emit_jump(ctx.emitter, &skip);
    ctx.emitter.label(&lookup);
    super::builtins::set_is_callable_strict_profile(ctx, crate::strict_php::is_enabled());
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), CELL);
    super::builtins::emit_is_callable_pointer_lookup(ctx, "__rt_is_callable_mixed");
    let Ok(()) = super::builtins::emit_active_eval_frame_is_callable(ctx, |ctx, reg| {
        abi::load_at_offset(ctx.emitter, reg, CELL);
        Ok::<(), std::convert::Infallible>(())
    });
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, accept);
    callable_scope::emit_scope_method_probe(ctx, accept, &skip);
    ctx.emitter.label(&skip);
}

/// Ends the binding for a `strict_types=1` caller: only an int for `float` still converts.
fn emit_strict_members(ctx: &mut FunctionContext<'_>, boxed: &str, refuse: &str) {
    let weak = ctx.next_label("bind_param_weak");
    let result = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result, STRICT);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &weak);
    // -- strict: PHP keeps the int to float widening and nothing else --
    emit_unless_flag(ctx, BIND_FLOAT, refuse);
    emit_tag_branch(ctx, 0, false, refuse);
    abi::load_at_offset(ctx.emitter, result, LOW);
    scalar::emit_int_result_to_float(ctx);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Float);
    abi::emit_jump(ctx.emitter, boxed);
    ctx.emitter.label(&weak);
}

/// Tries the coercive `int` and `float` members, in that order.
fn emit_weak_numeric_members(ctx: &mut FunctionContext<'_>, boxed: &str, refuse: &str) {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let int_member = ctx.next_label("bind_param_int");
    let float_member = ctx.next_label("bind_param_float");
    let done = ctx.next_label("bind_param_not_numeric");
    // null, arrays, resources and callables never convert; an object only to string.
    let object = ctx.next_label("bind_param_object");
    emit_tag_branch(ctx, 6, true, &object);
    emit_tag_above_branch(ctx, 3, refuse);
    // -- int|float and a string: the string's own numeric form picks the member --
    emit_unless_flag(ctx, BIND_INT, &float_member);
    emit_unless_flag(ctx, BIND_FLOAT, &int_member);
    emit_tag_branch(ctx, 1, false, &int_member);
    abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 0), LOW);
    abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 1), HIGH);
    abi::emit_call_label(ctx.emitter, "__rt_str_numeric_value");
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz x2, {done}"));               // only a string numeric as a whole converts
            emit_box_runtime_payload_as_mixed(ctx.emitter, "x0", "x1", "xzr");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rdx, rdx");                           // is the string numeric as a whole?
            ctx.emitter.instruction(&format!("jnz {done}"));                    // only a string numeric as a whole converts
            ctx.emitter.instruction("xor esi, esi");                            // scalar payloads have no high word
            emit_box_runtime_payload_as_mixed(ctx.emitter, "rax", "rdi", "rsi");
        }
    }
    abi::emit_jump(ctx.emitter, boxed);
    // -- int: numeric strings, lossless or deprecated floats, booleans --
    ctx.emitter.label(&int_member);
    abi::load_at_offset(ctx.emitter, result, CELL);
    abi::emit_call_label(ctx.emitter, scalar::INVOKER_INT_PARAM_HELPER);
    emit_branch_if_refused(ctx.emitter, &float_member);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    abi::emit_jump(ctx.emitter, boxed);
    // -- float: numeric strings, integers and booleans --
    ctx.emitter.label(&float_member);
    emit_unless_flag(ctx, BIND_FLOAT, &done);
    abi::load_at_offset(ctx.emitter, result, CELL);
    abi::emit_call_label(ctx.emitter, scalar::INVOKER_FLOAT_PARAM_HELPER);
    emit_branch_if_refused(ctx.emitter, &done);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Float);
    abi::emit_jump(ctx.emitter, boxed);
    // -- an object converts only through Stringable --
    ctx.emitter.label(&object);
    emit_unless_flag(ctx, BIND_STRING, refuse);
    emit_stringable_member(ctx, boxed);
    abi::emit_jump(ctx.emitter, refuse);
    ctx.emitter.label(&done);
}

/// Binds a `Stringable` object to a coercive `string` member through `__toString()`; any
/// other object falls through.
fn emit_stringable_member(ctx: &mut FunctionContext<'_>, boxed: &str) {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let eval_bridge = ctx.module.required_runtime_features.eval_bridge;
    let convert = ctx.next_label("bind_param_stringable");
    let skip = ctx.next_label("bind_param_not_stringable");
    let native = super::objects::classify_named_target(ctx, "Stringable");
    if native.is_none() && !eval_bridge {
        return;
    }
    if let Some((id, kind)) = native {
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 0), CELL);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), id as i64);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), kind);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_instanceof");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &convert);
    }
    if eval_bridge {
        let (name, len) = ctx.data.add_string(b"Stringable");
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 0), 0);
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(target, 1), CELL);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 2), &name);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), len as i64);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 4), 0);
        abi::emit_call_label(ctx.emitter, &target.extern_symbol("__elephc_eval_object_is_a"));
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &convert);
    }
    abi::emit_jump(ctx.emitter, &skip);
    ctx.emitter.label(&convert);
    abi::load_at_offset(ctx.emitter, result, CELL);
    if eval_bridge {
        // -- the text is boxed from a copy whose owner word is then freed --
        abi::emit_reserve_temporary_stack(ctx.emitter, 16);
        scalar::emit_eval_aware_object_text(ctx, 0);
        emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    } else {
        // An object's cast already returns an owned string, which the box takes over.
        abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
        emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
    }
    abi::emit_jump(ctx.emitter, boxed);
    ctx.emitter.label(&skip);
}

/// Converts the cell in the integer result register to an owned string and boxes it.
fn emit_owned_string_cell(ctx: &mut FunctionContext<'_>) {
    let string = ctx.next_label("bind_param_string_payload");
    let persist = ctx.next_label("bind_param_string_persist");
    abi::emit_owned_mixed_string(ctx.emitter, &string, &persist);
    emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
}

/// Converts any remaining scalar for a coercive `string` member.
fn emit_weak_string_member(ctx: &mut FunctionContext<'_>, boxed: &str) {
    let skip = ctx.next_label("bind_param_not_string");
    // -- string: every scalar has a text form --
    emit_unless_flag(ctx, BIND_STRING, &skip);
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), CELL);
    emit_owned_string_cell(ctx);
    abi::emit_jump(ctx.emitter, boxed);
    ctx.emitter.label(&skip);
}

/// Converts any remaining scalar for a coercive `bool` member.
fn emit_weak_bool_member(ctx: &mut FunctionContext<'_>, boxed: &str) {
    let skip = ctx.next_label("bind_param_not_bool");
    // -- bool: every scalar has a truth value --
    emit_unless_flag(ctx, BIND_BOOL, &skip);
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), CELL);
    if ctx.emitter.target.arch == Arch::X86_64 {
        abi::load_at_offset(ctx.emitter, "rdi", CELL);
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    abi::emit_jump(ctx.emitter, boxed);
    ctx.emitter.label(&skip);
}

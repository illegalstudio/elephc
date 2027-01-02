//! Purpose:
//! Lowers `array_multisort()` through typed indexed and boxed storage with php-src's full
//! variadic grammar: one or more by-reference array receivers sorted in lockstep, with
//! interspersed integer sort flags that modify the preceding array.
//!
//! Called from:
//! - The array builtin facade for RuntimeFnId::ArrayMultisort.
//!
//! Key details:
//! - The operand list is parsed with php-src's own state machine: the first argument must be an
//!   array, every later argument is either another array or an integer flag, at most one order
//!   flag (SORT_ASC/SORT_DESC) and one type flag (SORT_REGULAR/SORT_NUMERIC/SORT_STRING) may
//!   follow each array, and a flag before any array is refused. Violations throw php-src's exact
//!   catchable TypeError/ValueError messages at run time, after every argument was evaluated.
//! - The legacy shape — exactly two array operands and no flags — keeps its original lowering
//!   (the tandem helpers and their ownership bookkeeping) untouched, so existing behavior and
//!   tests are preserved byte-for-byte.
//! - Every other shape lowers through the generalized path: each receiver is separated and
//!   published like the legacy path, then a stack descriptor of {payload, comparator} pairs is
//!   handed to `__rt_array_multisort_n`, which sorts all receivers in lockstep with per-array
//!   comparators. Mixed (boxed) receivers are validated at run time like the legacy boxed path.
//! - Sort flags must be compile-time constants (SORT_ASC and friends fold to `const_i64`); a
//!   flag whose value is only known at run time is refused with a clear diagnostic.

use super::*;

/// php-src's sort-flag constants (verified against PHP 8.5.10).
const MULTISORT_FLAG_REGULAR: i64 = 0;
const MULTISORT_FLAG_NUMERIC: i64 = 1;
const MULTISORT_FLAG_STRING: i64 = 2;
const MULTISORT_FLAG_DESC: i64 = 3;
const MULTISORT_FLAG_ASC: i64 = 4;
/// php-src masks this bit off before classifying a flag (`Z_LVAL & ~PHP_SORT_FLAG_CASE`).
const MULTISORT_FLAG_CASE_BIT: i64 = 8;

/// Sort order for one receiver (php-src's PHP_SORT_ASC / PHP_SORT_DESC).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MultisortOrder {
    Ascending,
    Descending,
}

/// Comparison type for one receiver (php-src's PHP_SORT_REGULAR / NUMERIC / STRING).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MultisortFlag {
    Regular,
    Numeric,
    String,
}

/// One parsed array receiver with its resolved order and comparison type.
struct MultisortReceiver {
    value: ValueId,
    order: MultisortOrder,
    flag: MultisortFlag,
}

/// The parse outcome: the receivers to sort, or a runtime error already emitted.
enum MultisortParse {
    Receivers(Vec<MultisortReceiver>),
    /// A php-src error was emitted; the call must not run.
    Thrown,
}

/// Storage kind of one generalized receiver.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverKind {
    /// A boxed `mixed` cell holding a normalized packed array.
    Boxed,
    /// A concrete indexed array whose slots are boxed Mixed cells.
    BoxedSlots,
    /// A concrete indexed array of raw integer (or empty) slots.
    ConcreteInt,
}

/// Lowers `array_multisort()` for every supported shape.
///
/// The legacy two-array no-flag shape keeps its original lowering. Every other shape — a single
/// array, three or more arrays, or any sort flags — parses the operands with php-src's state
/// machine and lowers through the generalized descriptor path.
pub(crate) fn lower_array_multisort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.is_empty() {
        // The registry contract rejects zero arguments at check time; keep a defensive guard.
        return Err(CodegenIrError::invalid_module(
            "array_multisort expected at least 1 arg, got 0",
        ));
    }
    match parse_multisort_operands(ctx, inst)? {
        MultisortParse::Thrown => {
            // The parse emitted php-src's error; store a placeholder result for the dead path.
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            return store_if_result(ctx, inst);
        }
        MultisortParse::Receivers(receivers) => {
            let flags_present = receivers.iter().any(|r| {
                r.order != MultisortOrder::Ascending || r.flag != MultisortFlag::Regular
            });
            if receivers.len() == 2 && !flags_present && inst.operands.len() == 2 {
                // Legacy shape: keep the original tandem lowering untouched.
                return lower_legacy_two_array_multisort(ctx, inst);
            }
            return lower_generalized_multisort(ctx, inst, &receivers);
        }
    }
}

/// Parses the call operands with php-src's argument state machine.
///
/// Array-like operands (indexed arrays and boxed `mixed`) become receivers; integer operands are
/// sort flags for the preceding receiver. Flag values must be compile-time constants. Every
/// violation throws php-src's verbatim catchable error at run time — after all arguments were
/// evaluated, before any receiver is mutated — and yields [`MultisortParse::Thrown`].
fn parse_multisort_operands(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<MultisortParse> {
    let mut receivers: Vec<MultisortReceiver> = Vec::new();
    let mut order_seen = false;
    let mut type_seen = false;
    for (index, &operand) in inst.operands.iter().enumerate() {
        let ty = ctx.value_php_type(operand)?.codegen_repr();
        match ty {
            PhpType::Array(_) | PhpType::Mixed => {
                receivers.push(MultisortReceiver {
                    value: operand,
                    order: MultisortOrder::Ascending,
                    flag: MultisortFlag::Regular,
                });
                order_seen = false;
                type_seen = false;
            }
            PhpType::Int => {
                let Some(value) = constant_int_operand(ctx, operand) else {
                    return Err(CodegenIrError::unsupported(
                        "array_multisort() with a sort flag whose value is not a compile-time constant; pass SORT_ASC, SORT_DESC, SORT_REGULAR, SORT_NUMERIC or SORT_STRING directly",
                    ));
                };
                let base = value & !MULTISORT_FLAG_CASE_BIT;
                match base {
                    MULTISORT_FLAG_ASC | MULTISORT_FLAG_DESC => {
                        if receivers.is_empty() || order_seen {
                            emit_multisort_argument_error(
                                ctx,
                                index,
                                ErrorKind::Type,
                                "must be an array or a sort flag that has not already been specified",
                            );
                            return Ok(MultisortParse::Thrown);
                        }
                        order_seen = true;
                        // php-src compares the FULL value against PHP_SORT_DESC, so a case-bit
                        // combination like 11 reads as ascending; mirror that quirk exactly.
                        receivers.last_mut().expect("checked non-empty").order =
                            if value == MULTISORT_FLAG_DESC {
                                MultisortOrder::Descending
                            } else {
                                MultisortOrder::Ascending
                            };
                    }
                    MULTISORT_FLAG_REGULAR | MULTISORT_FLAG_NUMERIC | MULTISORT_FLAG_STRING => {
                        if receivers.is_empty() || type_seen {
                            emit_multisort_argument_error(
                                ctx,
                                index,
                                ErrorKind::Type,
                                "must be an array or a sort flag that has not already been specified",
                            );
                            return Ok(MultisortParse::Thrown);
                        }
                        if value & MULTISORT_FLAG_CASE_BIT != 0 {
                            return Err(CodegenIrError::unsupported(
                                "array_multisort() with SORT_FLAG_CASE combinations is not supported",
                            ));
                        }
                        type_seen = true;
                        receivers.last_mut().expect("a type flag follows an array").flag =
                            match base {
                                MULTISORT_FLAG_NUMERIC => MultisortFlag::Numeric,
                                MULTISORT_FLAG_STRING => MultisortFlag::String,
                                _ => MultisortFlag::Regular,
                            };
                    }
                    // SORT_LOCALE_STRING (5) and SORT_NATURAL (6) are valid php-src type flags
                    // whose comparison this runtime does not implement. php-src still classifies
                    // them as flags first, so a misplaced or duplicate one throws the same
                    // TypeError as any other misplaced flag before the comparison is considered.
                    5 | 6 => {
                        if receivers.is_empty() || type_seen {
                            emit_multisort_argument_error(
                                ctx,
                                index,
                                ErrorKind::Type,
                                "must be an array or a sort flag that has not already been specified",
                            );
                            return Ok(MultisortParse::Thrown);
                        }
                        return Err(CodegenIrError::unsupported(
                            "array_multisort() with SORT_LOCALE_STRING or SORT_NATURAL is not supported",
                        ));
                    }
                    _ => {
                        emit_multisort_argument_error(
                            ctx,
                            index,
                            ErrorKind::Value,
                            "must be a valid sort flag",
                        );
                        return Ok(MultisortParse::Thrown);
                    }
                }
            }
            _ => {
                // Statically non-array, non-integer: the checker rejects these with the same
                // message; if one reaches codegen (narrowed Mixed), throw php-src's TypeError.
                emit_multisort_argument_error(
                    ctx,
                    index,
                    ErrorKind::Type,
                    "must be an array or a sort flag",
                );
                return Ok(MultisortParse::Thrown);
            }
        }
    }
    if receivers.is_empty() {
        // Every operand was a flag: php-src refuses a flag before any array.
        emit_multisort_argument_error(
            ctx,
            0,
            ErrorKind::Type,
            "must be an array or a sort flag that has not already been specified",
        );
        return Ok(MultisortParse::Thrown);
    }
    Ok(MultisortParse::Receivers(receivers))
}

/// Which php-src error class an argument violation throws.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ErrorKind {
    Type,
    Value,
}

/// Emits php-src's verbatim catchable error for argument position `index` (0-based).
///
/// php-src names the first parameter (`$array`) in its message and leaves later positions
/// unnamed, for both the TypeError and the ValueError forms.
fn emit_multisort_argument_error(
    ctx: &mut FunctionContext<'_>,
    index: usize,
    kind: ErrorKind,
    suffix: &str,
) {
    let message = if index == 0 {
        format!("array_multisort(): Argument #1 ($array) {suffix}")
    } else {
        format!("array_multisort(): Argument #{} {suffix}", index + 1)
    };
    match kind {
        ErrorKind::Type => crate::codegen::lower_inst::exceptions::emit_type_error(ctx, &message),
        ErrorKind::Value => {
            crate::codegen::lower_inst::exceptions::emit_value_error(ctx, &message)
        }
    }
}

/// Reads the compile-time constant integer a flag operand folds to (`const_i64`).
fn constant_int_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Option<i64> {
    let value_ref = ctx.function.value(value)?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return None;
    };
    let inst_ref = ctx.function.instruction(inst)?;
    if inst_ref.op == Op::ConstI64 {
        if let Some(Immediate::I64(constant)) = inst_ref.immediate {
            return Some(constant);
        }
    }
    None
}

/// Lowers any non-legacy shape through the generalized N-receiver descriptor path.
///
/// Each receiver is separated and published exactly like the legacy path (boxed receivers through
/// the boxed normalizer, concrete receivers through the consuming COW split), then a stack
/// descriptor of {payload pointer, comparator pointer} pairs is handed to
/// `__rt_array_multisort_n`, which validates equal lengths and sorts every receiver in lockstep.
fn lower_generalized_multisort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receivers: &[MultisortReceiver],
) -> Result<()> {
    // -- classify each receiver's storage kind --
    let mut kinds = Vec::with_capacity(receivers.len());
    for receiver in receivers {
        let ty = ctx.value_php_type(receiver.value)?;
        let repr = ty.codegen_repr();
        if repr == PhpType::Mixed {
            kinds.push(ReceiverKind::Boxed);
            continue;
        }
        let elem = eight_byte_indexed_array_element_type(ty, "array_multisort")?;
        match elem.codegen_repr() {
            PhpType::Int | PhpType::Void => kinds.push(ReceiverKind::ConcreteInt),
            PhpType::Mixed => kinds.push(ReceiverKind::BoxedSlots),
            other => {
                return Err(CodegenIrError::unsupported(format!(
                    "array_multisort for concrete indexed-array element type {:?}; only integer or empty arrays, or boxed Mixed scalar arrays, are supported",
                    other
                )))
            }
        }
    }
    // A concrete integer array compares its slots as integers under SORT_REGULAR and SORT_NUMERIC
    // alike; SORT_STRING would compare decimal spellings, which this runtime does not implement.
    for (receiver, kind) in receivers.iter().zip(&kinds) {
        if receiver.flag == MultisortFlag::String
            && matches!(kind, ReceiverKind::ConcreteInt)
        {
            return Err(CodegenIrError::unsupported(
                "array_multisort() with SORT_STRING on a concrete integer array is not supported; use a boxed (mixed) array receiver",
            ));
        }
    }

    // -- validate boxed receivers at run time, then separate and publish every receiver --
    prepare_generalized_receivers(ctx, receivers, &kinds)?;

    // -- build the {payload, comparator} descriptor on the stack --
    let count = receivers.len();
    let entry_bytes = 24usize;
    let alloc = (entry_bytes * count + 15) & !15;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("sub sp, sp, #{alloc}")); // reserve the descriptor block, 16-byte aligned
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("sub rsp, {alloc}")); // reserve the descriptor block, 16-byte aligned
        }
    }
    for (index, (receiver, kind)) in receivers.iter().zip(&kinds).enumerate() {
        let offset = entry_bytes * index;
        // -- payload pointer into x10/r10 --
        match kind {
            ReceiverKind::Boxed => {
                // A boxed cell keeps its normalized packed payload at cell+8.
                load_boxed_payload_to_scratch(ctx, receiver.value)?;
            }
            ReceiverKind::BoxedSlots | ReceiverKind::ConcreteInt => {
                ctx.load_value_to_reg(receiver.value, scratch_payload_reg(ctx))?;
            }
        }
        store_desc_word(ctx, offset, scratch_payload_reg(ctx));
        // -- comparator pointer into the scratch register, then store at offset+8 --
        let comparator = multisort_comparator_label(receiver, *kind);
        abi::emit_symbol_address(ctx.emitter, scratch_payload_reg(ctx), comparator);
        store_desc_word(ctx, offset + 8, scratch_payload_reg(ctx));
        // -- reserved word stays zero --
        abi::emit_load_int_immediate(ctx.emitter, scratch_payload_reg(ctx), 0);
        store_desc_word(ctx, offset + 16, scratch_payload_reg(ctx));
    }
    // -- call __rt_array_multisort_n(descriptor, count) --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, sp"); // x0 = descriptor base
            abi::emit_load_int_immediate(ctx.emitter, "x1", count as i64);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rsp"); // rdi = descriptor base
            abi::emit_load_int_immediate(ctx.emitter, "rsi", count as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_multisort_n");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("add sp, sp, #{alloc}")); // release the descriptor block
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("add rsp, {alloc}")); // release the descriptor block
        }
    }
    finish_array_multisort(ctx, inst)
}

/// The scratch register used while building the descriptor.
fn scratch_payload_reg(ctx: &FunctionContext<'_>) -> &'static str {
    abi::secondary_scratch_reg(ctx.emitter)
}

/// Stores a register into the descriptor word at `offset` from the stack pointer.
fn store_desc_word(ctx: &mut FunctionContext<'_>, offset: usize, reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("str {}, [sp, #{}]", reg, offset)); // publish one descriptor word
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov QWORD PTR [rsp + {}], {}", offset, reg)); // publish one descriptor word
        }
    }
}

/// Loads a boxed receiver's normalized packed payload pointer into the scratch register.
fn load_boxed_payload_to_scratch(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let reg = scratch_payload_reg(ctx);
    ctx.load_value_to_reg(array, reg)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {}, [{}, #8]", reg, reg)); // borrow the normalized packed payload from its unique cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + 8]", reg, reg)); // borrow the normalized packed payload from its unique cell
        }
    }
    Ok(())
}

/// Selects the comparator helper label for one receiver's kind, flag and order.
fn multisort_comparator_label(receiver: &MultisortReceiver, kind: ReceiverKind) -> &'static str {
    let descending = receiver.order == MultisortOrder::Descending;
    match kind {
        ReceiverKind::ConcreteInt => {
            if descending {
                "__rt_ms_cmp_int_desc"
            } else {
                "__rt_ms_cmp_int_asc"
            }
        }
        ReceiverKind::Boxed | ReceiverKind::BoxedSlots => match receiver.flag {
            MultisortFlag::Regular => {
                if descending {
                    "__rt_ms_cmp_boxed_regular_desc"
                } else {
                    "__rt_ms_cmp_boxed_regular_asc"
                }
            }
            MultisortFlag::Numeric => {
                if descending {
                    "__rt_ms_cmp_boxed_numeric_desc"
                } else {
                    "__rt_ms_cmp_boxed_numeric_asc"
                }
            }
            MultisortFlag::String => {
                if descending {
                    "__rt_ms_cmp_boxed_string_desc"
                } else {
                    "__rt_ms_cmp_boxed_string_asc"
                }
            }
        },
    }
}

/// Validates, separates and publishes every generalized receiver.
///
/// Boxed receivers are validated as packed arrays at run time (php-src's per-position TypeError
/// for non-arrays) and normalized through the existing boxed prep. Concrete receivers go through
/// the consuming COW split. Receivers that resolve to the same local slot alias one another: the
/// first is prepared and each later alias copies its updated value, exactly like the legacy
/// path's aliased branch, including the detached-lease retirement.
fn prepare_generalized_receivers(
    ctx: &mut FunctionContext<'_>,
    receivers: &[MultisortReceiver],
    kinds: &[ReceiverKind],
) -> Result<()> {
    let mut slots = Vec::with_capacity(receivers.len());
    let mut places = Vec::with_capacity(receivers.len());
    for receiver in receivers {
        let place = ReceiverPlace::resolve(ctx, receiver.value)?;
        let slot = place.slot().ok_or_else(|| {
            CodegenIrError::unsupported("array_multisort receiver without lowered local storage")
        })?;
        places.push(place);
        slots.push(slot);
    }
    for (index, (receiver, kind)) in receivers.iter().zip(kinds).enumerate() {
        // -- runtime validation for boxed receivers --
        if matches!(kind, ReceiverKind::Boxed) {
            require_boxed_indexed_multisort_array_at(ctx, receiver.value, index)?;
        }
        // -- alias handling --
        let alias_of = (0..index).find(|&earlier| slots[earlier] == slots[index]);
        if alias_of.is_some() {
            // Two receivers naming the same local slot share one payload. The lockstep swap in
            // `__rt_array_multisort_n` exchanges slot words once per descriptor entry, so a shared
            // payload would be swapped twice and end up unmoved, while php-src applies the sorted
            // permutation once per unique array. Refuse loudly instead of mis-sorting; the legacy
            // two-array shape keeps its own alias handling.
            return Err(CodegenIrError::unsupported(
                "array_multisort with the same array passed twice in a variadic (3+ argument or flagged) call is not supported yet; pass each array once",
            ));
        }
        // -- independent receiver: separate, split and publish --
        match kind {
            ReceiverKind::Boxed => {
                prepare_boxed_multisort_receiver(ctx, receiver.value)?;
            }
            ReceiverKind::BoxedSlots | ReceiverKind::ConcreteInt => {
                places[index].prepare_consuming_storeback(ctx, receiver.value)?;
                ensure_unique_sort_source(ctx, receiver.value)?;
                places[index].store_back_after_consuming_split(ctx, receiver.value)?;
            }
        }
    }
    // -- reject non-scalar boxed elements before any comparator reads them --
    for (receiver, kind) in receivers.iter().zip(kinds) {
        match kind {
            ReceiverKind::Boxed => {
                load_boxed_array_payload(ctx, receiver.value, 0)?;
                abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
            }
            ReceiverKind::BoxedSlots => {
                ctx.load_value_to_reg(receiver.value, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
                abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
            }
            ReceiverKind::ConcreteInt => {}
        }
    }
    Ok(())
}

/// Validates a boxed receiver as a packed array at run time, with php-src's per-position message.
///
/// Unlike the legacy two-array guard (which shares one message), the generalized path names the
/// argument position so a dynamic non-array fails with php-src's verbatim TypeError. A boxed
/// FIRST argument that holds an integer at run time goes through php-src's flag parse before it
/// is refused: with no array seen yet, every valid sort flag value is "not already specified"
/// and any other integer "is not a valid sort flag", so the guard dispatches on the unboxed
/// value to throw the verbatim message PHP would throw for that integer. A boxed value that IS
/// an array but stores a hash (runtime tag 5) keeps the legacy guard's own wording: php-src
/// would sort it, this runtime only moves packed payloads, and the position-aware message would
/// misdescribe the value as a non-array.
fn require_boxed_indexed_multisort_array_at(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: usize,
) -> Result<()> {
    let valid = ctx.next_label("array_multisort_boxed_indexed");
    let not_indexed = ctx.next_label("array_multisort_boxed_hash");
    ctx.load_value_to_result(array)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {tag_reg}, #4"));             // only packed PHP array payloads fit the supported key model
            ctx.emitter.instruction(&format!("b.eq {valid}"));                  // continue after validating the runtime layout
            ctx.emitter.instruction(&format!("cmp {tag_reg}, #5"));             // runtime tag 5 stores a hash, not a packed payload
            ctx.emitter.instruction(&format!("b.eq {not_indexed}"));            // refuse it with the legacy guard's own wording
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {tag_reg}, 4"));              // only packed PHP array payloads fit the supported key model
            ctx.emitter.instruction(&format!("je {valid}"));                    // continue after validating the runtime layout
            ctx.emitter.instruction(&format!("cmp {tag_reg}, 5"));              // runtime tag 5 stores a hash, not a packed payload
            ctx.emitter.instruction(&format!("je {not_indexed}"));              // refuse it with the legacy guard's own wording
        }
    }
    if index == 0 {
        // The branches below jump over the generic error emission, so the unbox payload
        // register still holds the integer value when the int path runs.
        let int_path = ctx.next_label("array_multisort_first_arg_int");
        let flag_valid = ctx.next_label("array_multisort_first_arg_flag_valid");
        let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {tag_reg}, #0"));         // runtime tag 0 carries a PHP int
                ctx.emitter.instruction(&format!("b.eq {int_path}"));           // flag-parse the integer like php-src does
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {tag_reg}, 0"));          // runtime tag 0 carries a PHP int
                ctx.emitter.instruction(&format!("je {int_path}"));             // flag-parse the integer like php-src does
            }
        }
        emit_multisort_argument_error(ctx, index, ErrorKind::Type, "must be an array or a sort flag");
        ctx.emitter.label(&int_path);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_load_int_immediate(ctx.emitter, "x9", !MULTISORT_FLAG_CASE_BIT);
                ctx.emitter.instruction(&format!("and {payload}, {payload}, x9")); // base = value & ~SORT_FLAG_CASE, php-src's classification mask
                ctx.emitter.instruction(&format!("cmp {payload}, #6"));         // valid flag bases are SORT_REGULAR..SORT_NATURAL (0..=6)
                ctx.emitter.instruction(&format!("b.ls {flag_valid}"));         // unsigned: negative bases read as huge and fail
            }
            Arch::X86_64 => {
                abi::emit_load_int_immediate(ctx.emitter, "r10", !MULTISORT_FLAG_CASE_BIT);
                ctx.emitter.instruction(&format!("and {payload}, r10"));        // base = value & ~SORT_FLAG_CASE, php-src's classification mask
                ctx.emitter.instruction(&format!("cmp {payload}, 6"));          // valid flag bases are SORT_REGULAR..SORT_NATURAL (0..=6)
                ctx.emitter.instruction(&format!("jbe {flag_valid}"));          // unsigned: negative bases read as huge and fail
            }
        }
        emit_multisort_argument_error(ctx, index, ErrorKind::Value, "must be a valid sort flag");
        ctx.emitter.label(&flag_valid);
        emit_multisort_argument_error(
            ctx,
            index,
            ErrorKind::Type,
            "must be an array or a sort flag that has not already been specified",
        );
    } else {
        emit_multisort_argument_error(ctx, index, ErrorKind::Type, "must be an array or a sort flag");
    }
    ctx.emitter.label(&not_indexed);
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx,
        "array_multisort() arguments must be indexed arrays",
    );
    ctx.emitter.label(&valid);
    Ok(())
}

/// The legacy exactly-two-array lowering, preserved byte-for-byte from the original backend.
///
/// Concrete integer or empty arrays use the direct tandem sorter. Arrays of Mixed slots and
/// declared PHP array parameters use the boxed tandem sorter, which compares runtime scalar values
/// by PHP rules. Every path separates and publishes both receivers before moving any slot owner.
fn lower_legacy_two_array_multisort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_multisort", 2)?;
    let arr1 = expect_operand(inst, 0)?;
    let arr2 = expect_operand(inst, 1)?;
    let ty1 = ctx.value_php_type(arr1)?;
    let ty2 = ctx.value_php_type(arr2)?;
    let repr1 = ty1.codegen_repr();
    let repr2 = ty2.codegen_repr();

    if repr1 == PhpType::Mixed && repr2 == PhpType::Mixed {
        return lower_boxed_array_multisort(ctx, inst, arr1, arr2);
    }
    if repr1 == PhpType::Mixed || repr2 == PhpType::Mixed {
        return Err(CodegenIrError::unsupported(
            "array_multisort with one boxed and one concrete array receiver",
        ));
    }

    let elem1 = eight_byte_indexed_array_element_type(ty1, "array_multisort")?;
    let elem2 = eight_byte_indexed_array_element_type(ty2, "array_multisort")?;
    let boxed_slots = elem1.codegen_repr() == PhpType::Mixed
        && elem2.codegen_repr() == PhpType::Mixed;
    let direct1 = matches!(elem1.codegen_repr(), PhpType::Int | PhpType::Void);
    let direct2 = matches!(elem2.codegen_repr(), PhpType::Int | PhpType::Void);
    if !boxed_slots && (!direct1 || !direct2) {
        return Err(CodegenIrError::unsupported(format!(
            "array_multisort for concrete indexed-array element types {:?} and {:?}; only integer or empty arrays, or boxed Mixed scalar arrays, are supported",
            elem1, elem2
        )));
    }

    prepare_multisort_receivers(ctx, arr1, arr2, false)?;

    if boxed_slots {
        emit_boxed_multisort_call(ctx, arr1, arr2)?;
    } else {
        emit_array_multisort_call(ctx, arr1, arr2, "__rt_array_multisort")?;
    }
    finish_array_multisort(ctx, inst)
}

/// Validates, separates and normalizes two declared PHP array receivers before boxed sorting.
fn lower_boxed_array_multisort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    arr1: ValueId,
    arr2: ValueId,
) -> Result<()> {
    require_boxed_indexed_multisort_array(ctx, arr1)?;
    require_boxed_indexed_multisort_array(ctx, arr2)?;
    prepare_multisort_receivers(ctx, arr1, arr2, true)?;
    emit_boxed_cell_multisort_call(ctx, arr1, arr2)?;
    finish_array_multisort(ctx, inst)
}

/// Separates distinct value places independently, but prepares an aliased reference only once.
/// Compare actual storage addresses, not payload pointers: separate value aliases need two COWs.
fn prepare_multisort_receivers(
    ctx: &mut FunctionContext<'_>,
    arr1: ValueId,
    arr2: ValueId,
    boxed: bool,
) -> Result<()> {
    let receiver1 = ReceiverPlace::resolve(ctx, arr1)?;
    let receiver2 = ReceiverPlace::resolve(ctx, arr2)?;
    let slot1 = receiver1.slot().ok_or_else(|| {
        CodegenIrError::unsupported("array_multisort receiver without lowered local storage")
    })?;
    let slot2 = receiver2.slot().ok_or_else(|| {
        CodegenIrError::unsupported("array_multisort receiver without lowered local storage")
    })?;
    let detached_second = detached_multisort_receiver_owner(ctx, slot2, arr2)?;
    detached_multisort_receiver_owner(ctx, slot1, arr1)?;
    let result = abi::int_result_reg(ctx.emitter);
    let first_address = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.materialize_local_storage_address(slot1, result)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.materialize_local_storage_address(slot2, result)?;
    abi::emit_pop_reg(ctx.emitter, first_address);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, x1");                              // compare the actual lvalue addresses before COW can relocate storage
            ctx.emitter.instruction("cset x0, eq");                             // one caller reference requires only one separation and publication
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, rsi");                            // compare the actual lvalue addresses before COW can relocate storage
            ctx.emitter.instruction("sete al");                                 // remember whether both arguments name the same caller reference
            ctx.emitter.instruction("movzx eax, al");                           // widen the alias predicate before preserving it across helpers
        }
    }
    abi::emit_push_reg(ctx.emitter, result);
    if boxed {
        prepare_boxed_multisort_receiver(ctx, arr1)?;
    } else {
        receiver1.prepare_consuming_storeback(ctx, arr1)?;
        ensure_unique_sort_source(ctx, arr1)?;
        receiver1.store_back_after_consuming_split(ctx, arr1)?;
    }
    abi::emit_pop_reg(ctx.emitter, result);
    let distinct = ctx.next_label("array_multisort_distinct_receivers");
    let ready = ctx.next_label("array_multisort_receivers_ready");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &distinct);
    // A concrete read from a widened Mixed slot owns a detached payload lease.
    // Retire that second old lease before replacing its cached pointer with the first result.
    if detached_second && arr1 != arr2 {
        ctx.load_value_to_result(arr2)?;
        abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    }
    ctx.load_value_to_result(arr1)?;
    ctx.store_result_value(arr2)?;
    abi::emit_jump(ctx.emitter, &ready);
    ctx.emitter.label(&distinct);
    if boxed {
        prepare_boxed_multisort_receiver(ctx, arr2)?;
    } else {
        receiver2.prepare_consuming_storeback(ctx, arr2)?;
        ensure_unique_sort_source(ctx, arr2)?;
        receiver2.store_back_after_consuming_split(ctx, arr2)?;
    }
    ctx.emitter.label(&ready);
    Ok(())
}

/// Identifies an independently unboxed array read that will transfer into a replacement box.
fn detached_multisort_receiver_owner(
    ctx: &FunctionContext<'_>,
    slot: crate::ir::LocalSlotId,
    value: ValueId,
) -> Result<bool> {
    let boxed_slot = ctx.local_php_type(slot)?.codegen_repr() == PhpType::Mixed;
    let boxed_value = ctx.value_php_type(value)?.codegen_repr() == PhpType::Mixed;
    if boxed_slot == boxed_value { return Ok(false); }
    // A raw Mixed load explicitly retains its detached array payload. Reference-cell
    // reads use the caller's representation directly and cannot reinterpret that storage.
    if !boxed_slot || ctx.local_stores_ref_cell_pointer(slot) {
        return Err(CodegenIrError::unsupported(
            "array_multisort receiver with incompatible reference storage representation",
        ));
    }
    Ok(true)
}

/// Rejects boxed hashes and non-array cells before either by-reference receiver is changed.
fn require_boxed_indexed_multisort_array(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<()> {
    let valid = ctx.next_label("array_multisort_boxed_indexed");
    ctx.load_value_to_result(array)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // only packed PHP array payloads fit the supported key model
            ctx.emitter.instruction(&format!("b.eq {valid}"));                  // continue after validating the runtime layout
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // only packed PHP array payloads fit the supported key model
            ctx.emitter.instruction(&format!("je {valid}"));                    // continue after validating the runtime layout
        }
    }
    crate::codegen::lower_inst::exceptions::emit_type_error(
        ctx,
        "array_multisort() arguments must be indexed arrays",
    );
    ctx.emitter.label(&valid);
    Ok(())
}

/// Publishes a unique boxed cell whose payload is an owned dense array of Mixed slots.
fn prepare_boxed_multisort_receiver(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<()> {
    super::boxed_mutation::prepare_boxed_array_receiver(ctx, array, "array_multisort")?;
    ctx.load_value_to_result(array)?;
    super::values::emit_loaded_boxed_array_values(
        ctx,
        "array_multisort() arguments must be indexed arrays",
    )?;
    // Conversion can retain an already normalized payload shared by another cell.
    // Consume that owner in payload COW before publishing the sortable slots.
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        abi::int_result_reg(ctx.emitter),
    );
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    super::boxed_mutation::install_boxed_array_payload(ctx, array, 4)?;
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Loads two boxed cell payloads, validates their runtime element tags and calls the tandem sorter.
fn emit_boxed_cell_multisort_call(
    ctx: &mut FunctionContext<'_>,
    arr1: ValueId,
    arr2: ValueId,
) -> Result<()> {
    load_boxed_array_payload(ctx, arr1, 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
    load_boxed_array_payload(ctx, arr2, 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
    load_boxed_array_payload(ctx, arr1, 0)?;
    load_boxed_array_payload(ctx, arr2, 1)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_multisort_boxed");
    Ok(())
}

/// Validates two already-unboxed arrays of Mixed slots and calls the boxed tandem sorter.
fn emit_boxed_multisort_call(
    ctx: &mut FunctionContext<'_>,
    arr1: ValueId,
    arr2: ValueId,
) -> Result<()> {
    ctx.load_value_to_reg(arr1, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
    ctx.load_value_to_reg(arr2, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_sort_require_scalars");
    emit_array_multisort_call(ctx, arr1, arr2, "__rt_array_multisort_boxed")
}

/// Loads one normalized packed-array payload from its boxed cell into an argument register.
fn load_boxed_array_payload(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    argument: usize,
) -> Result<()> {
    let register = abi::int_arg_reg_name(ctx.emitter.target, argument);
    ctx.load_value_to_reg(array, register)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {register}, [{register}, #8]")); // borrow the normalized packed payload from its unique cell
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {register}, QWORD PTR [{register} + 8]")); // borrow the normalized packed payload from its unique cell
        }
    }
    Ok(())
}

/// Materializes both array operands in ABI order and invokes the selected tandem sorter.
fn emit_array_multisort_call(
    ctx: &mut FunctionContext<'_>,
    arr1: ValueId,
    arr2: ValueId,
    helper: &str,
) -> Result<()> {
    ctx.load_value_to_reg(arr1, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    ctx.load_value_to_reg(arr2, abi::int_arg_reg_name(ctx.emitter.target, 1))?;
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Converts a helper status into PHP's true result or the equal-length ValueError.
fn finish_array_multisort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let success = ctx.next_label("array_multisort_equal_lengths");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz x0, {success}"));            // a nonzero status means every array had the same length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // inspect the tandem sorter's equal-length status
            ctx.emitter.instruction(&format!("jnz {success}"));                 // continue only after a successful sort
        }
    }
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        "Array sizes are inconsistent",
    );
    ctx.emitter.label(&success);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        1,
    );
    store_if_result(ctx, inst)
}

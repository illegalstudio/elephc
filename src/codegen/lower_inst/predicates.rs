//! Purpose:
//! Lowers predicate EIR opcodes such as null checks, PHP truthiness, and Mixed tag tests.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - PHP string truthiness is special: only `""` and `"0"` are false.
//! - Mixed predicates unbox the runtime cell before comparing the concrete tag.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{Instruction, IrType, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{expect_operand, store_if_result};
use crate::codegen::{CodegenIrError, Result};

/// Lowers scalar PHP truthiness into a concrete boolean integer result.
pub(super) fn lower_is_truthy(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    emit_value_truthiness(ctx, value, inst.op.name())?;
    store_if_result(ctx, inst)
}

/// Emits PHP truthiness for one value into the integer result register.
///
/// Split out of [`lower_is_truthy`] so a lowering that needs PHP's boolean conversion for an
/// argument, rather than for an `IsTruthy` instruction, can reuse it. `op_name` only names the
/// caller in the unsupported-type error.
pub(in crate::codegen::lower_inst) fn emit_value_truthiness(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    op_name: &str,
) -> Result<()> {
    // The storage decides first: an inline nullable integer can carry a PHP type (an `int|null`
    // union) whose match arm below would treat the tag/payload pair as a boxed Mixed cell.
    if ctx.value_ir_type(value)? == IrType::TaggedScalar {
        return emit_tagged_scalar_truthiness(ctx, value);
    }
    match ctx.raw_value_php_type(value)? {
        // A packed record address (buffer element or nested record) is one pointer word, and so
        // is a `?ptr<T>` (null is 0); its union must not reach the Mixed cell arm below. A buffer
        // handle is one word too: every issued handle is nonzero, and the invalid handle 0 that a
        // missed array read answers is falsy, as `empty()` and `??` already treat it.
        ty if matches!(
            ty,
            PhpType::Bool
                | PhpType::False
                | PhpType::Int
                | PhpType::Pointer(_)
                | PhpType::Packed(_)
                | PhpType::Buffer(_)
        ) || crate::types::is_nullable_pointer_type(&ty) => {
            ctx.load_value_to_result(value)?;
            emit_int_result_nonzero_bool(ctx);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            emit_float_result_nonzero_bool(ctx);
        }
        PhpType::Str => emit_string_truthiness(ctx, value)?,
        ty if ty.codegen_repr() == PhpType::TaggedScalar => {
            emit_tagged_scalar_truthiness(ctx, value)?;
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            emit_array_truthiness(ctx, value)?;
        }
        PhpType::Object(_) => emit_object_truthiness(ctx, value)?,
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
        }
        PhpType::Packed(_) | PhpType::Resource(_) => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                op_name, other
            )))
        }
    }
    Ok(())
}

/// Emits PHP truthiness for a tagged scalar: null is false, otherwise integer truthiness.
fn emit_tagged_scalar_truthiness(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let null_label = ctx.next_label("tagged_truthy_null");
    let done_label = ctx.next_label("tagged_truthy_done");
    ctx.load_value_to_result(value)?;
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    emit_int_result_nonzero_bool(ctx);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits whether an object-typed value is a live object rather than PHP null.
///
/// An object-typed slot still carries PHP null as a zero pointer or as the in-band
/// null-container sentinel a missed read produces (the same pair `is_null()` tests), so the
/// answer is "not null" rather than a constant. Used by object truthiness (conditions such as
/// `if ($row = $it->next())` and by `(bool)` / `boolval()`, issue #1492) and by `is_object()`.
pub(super) fn emit_object_truthiness(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("object_truthy_null");
    let done_label = ctx.next_label("object_truthy_done");
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        result_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits PHP array truthiness by checking the runtime container length header.
pub(super) fn emit_array_truthiness(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("array_truthy_null");
    let done_label = ctx.next_label("array_truthy_done");
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        result_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, 0);
    emit_int_result_nonzero_bool(ctx);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Lowers static and boxed Mixed null checks into a concrete boolean integer result.
pub(super) fn lower_is_null(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    emit_is_null_result(ctx, value)?;
    store_if_result(ctx, inst)
}

/// Emits an `is_null` boolean result for static nulls and boxed Mixed payloads.
pub(super) fn emit_is_null_result(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    // A `?ptr<T>` is one pointer word where 0 is null.
    if crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(value)?) {
        ctx.load_value_to_result(value)?;
        super::builtins::emit_int_result_zero_bool(ctx);
        return Ok(());
    }
    match ctx.value_php_type(value)? {
        PhpType::Mixed | PhpType::Union(_) => emit_mixed_tag_eq(ctx, value, 8),
        // A buffer handle is one raw word and 0 is never issued: a missed element or key read
        // and an empty `array_pop()`/`array_shift()` answer it, so `??` takes its default.
        PhpType::Buffer(_) => {
            ctx.load_value_to_result(value)?;
            super::builtins::emit_int_result_zero_bool(ctx);
            Ok(())
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
            Ok(())
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            emit_tagged_scalar_null_bool(ctx);
            Ok(())
        }
        // Bool-typed slots carry the in-band null sentinel even under `--null-repr=tagged`:
        // `array_access_element_result_type` only widens *Int* element reads to the
        // null-capable `TaggedScalar`, so a missed read of a `bool`/`false` element still
        // returns the raw `NULL_SENTINEL` word. Answering "never null" for those (as the
        // tagged shortcut below does for Int) made `$a[$k] ?? false` take the *value* branch
        // on a miss and leak the sentinel — rendering as `true` (or as the literal
        // 9223372036854775806 in string context). A genuine bool is only ever 0 or 1, so the
        // sentinel comparison is exact here and never misfires on a real value.
        PhpType::Bool | PhpType::False => {
            ctx.load_value_to_result(value)?;
            emit_int_result_null_sentinel_bool(ctx);
            Ok(())
        }
        // Float-typed slots have no tagged representation either, so a silent miss on a
        // `float` element marks itself with the in-band `NULL_SENTINEL` word reinterpreted as
        // a quiet NaN (`emit_float_null_sentinel`). Answering a constant "never null" here —
        // which the catch-all arm below used to do — made `$a[$k] ?? $d` take the *value*
        // branch on a miss and hand the caller `0` instead of the default. The comparison is
        // on raw bits, not a float compare: `fcmp`/`ucomisd` report a NaN as *unordered*, and
        // the sentinel payload differs from the `NAN` a PHP program can store, so a genuine
        // stored `NAN` element is never mistaken for a miss.
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_float_result_bits_to_int_result(ctx.emitter);
            emit_int_result_null_sentinel_bool(ctx);
            Ok(())
        }
        // A callable slot is a descriptor pointer, never the in-band sentinel, and a missed
        // `callable` element read returns the sentinel under every null representation (only
        // Int reads widen to `TaggedScalar`). Answering "never null" under the tagged
        // representation made `static::$resolvers[$driver] ?? null` take the value branch and
        // hand back a truthy null descriptor (Laravel's `Connection::getResolver()`).
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            emit_int_result_null_sentinel_bool(ctx);
            Ok(())
        }
        PhpType::Int => {
            if crate::codegen::sentinels::null_repr_is_tagged() {
                abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
                return Ok(());
            }
            ctx.load_value_to_result(value)?;
            emit_int_result_null_sentinel_bool(ctx);
            Ok(())
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Object(_) => {
            ctx.load_value_to_result(value)?;
            emit_int_result_null_container_bool(ctx);
            Ok(())
        }
        PhpType::Str => emit_string_null_bool(ctx, value),
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            Ok(())
        }
    }
}

/// Treats the dedicated string-pointer sentinel used by miss fallbacks as PHP null.
fn emit_string_null_bool(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(value, "x1", "x2")?;
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x1, x9");                              // distinguish a missing string from a real empty string
            ctx.emitter.instruction("cset x0, eq");                             // materialize true only for the null string representation
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(value, "rax", "rdx")?;
            abi::emit_load_int_immediate(ctx.emitter, "r10", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r10");                            // distinguish a missing string from a real empty string
            ctx.emitter.instruction("sete al");                                 // materialize true only for the null string representation
            ctx.emitter.instruction("movzx rax, al");                           // widen the null predicate byte
        }
    }
    Ok(())
}

/// Compares the loaded container pointer against PHP's null representations — a zero
/// pointer or the in-band null-container sentinel produced by missed reads of refcounted
/// slots — and materializes the boolean result.
fn emit_int_result_null_container_bool(ctx: &mut FunctionContext<'_>) {
    let null_label = ctx.next_label("is_null_container");
    let done_label = ctx.next_label("is_null_container_done");
    let result_reg = abi::int_result_reg(ctx.emitter);
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        result_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    ctx.emitter.label(&done_label);
}

/// Compares the loaded tagged-scalar tag register against PHP's null tag.
fn emit_tagged_scalar_null_bool(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let cmp_inst = format!(
                "cmp x1, #{}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // compare the tagged scalar tag against PHP null
            ctx.emitter.instruction("cset x0, eq");                             // materialize true when the tagged scalar is null
        }
        Arch::X86_64 => {
            let cmp_inst = format!(
                "cmp rdx, {}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // compare the tagged scalar tag against PHP null
            ctx.emitter.instruction("sete al");                                 // materialize true when the tagged scalar is null
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the integer result register
        }
    }
}

/// Compares the loaded integer result against elephc's scalar null sentinel.
fn emit_int_result_null_sentinel_bool(ctx: &mut FunctionContext<'_>) {
    let sentinel_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, sentinel_reg, 0x7fff_ffff_ffff_fffe);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, {}", sentinel_reg));      // compare the scalar value with the runtime null sentinel
            ctx.emitter.instruction("cset x0, eq");                             // materialize true when the scalar carries the null sentinel
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {}", sentinel_reg));     // compare the scalar value with the runtime null sentinel
            ctx.emitter.instruction("sete al");                                 // materialize true when the scalar carries the null sentinel
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the integer result register
        }
    }
}

/// Emits a boolean result for whether a boxed Mixed value has the given runtime tag.
pub(super) fn emit_mixed_tag_eq(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    tag: u8,
) -> Result<()> {
    let tag_reg = emit_concrete_mixed_tag(ctx, value, "mixed tag predicate")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #{}", tag_reg, tag));     // compare the runtime tag against the expected tag
            ctx.emitter.instruction("cset x0, eq");                             // materialize the tag predicate as boolean 1 on match
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", tag_reg, tag));      // compare the runtime tag against the expected tag
            ctx.emitter.instruction("sete al");                                 // materialize the tag predicate in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the tag predicate byte into the integer result register
        }
    }
    Ok(())
}

/// Loads a concrete runtime tag without paying for `__rt_mixed_unbox` on ordinary cells.
///
/// A boxed cell's first word is its concrete tag. A null pointer means the null tag (8), and
/// only a nested Mixed wrapper (tag 7) needs the peeling helper, which can reach an integer,
/// string, array, or null payload. The returned register holds the concrete tag.
fn emit_concrete_mixed_tag(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    context: &str,
) -> Result<String> {
    let ty = ctx.load_value_to_result(value)?;
    // An inline tagged scalar already carries its runtime tag in the second word; the tag
    // space is the Mixed one (int 0, null 8), so no cell load or helper call is needed (#1999).
    match ty.codegen_repr() {
        PhpType::TaggedScalar => Ok(
            crate::codegen_support::sentinels::tagged_scalar_tag_reg(ctx.emitter).to_string(),
        ),
        PhpType::Mixed | PhpType::Union(_) => {
            let peeled = ctx.next_label("mixed_tag_peeled");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("mov x10, x0");                     // keep the cell across the fast tag load
                    ctx.emitter.instruction("mov x0, #8");                      // a null pointer unboxes to the null tag
                    ctx.emitter.instruction(&format!("cbz x10, {peeled}"));     // stop once null already carries the tag
                    ctx.emitter.instruction("ldr x0, [x10]");                   // read the concrete tag from the cell's first word
                    ctx.emitter.instruction("cmp x0, #7");                      // does this cell wrap another Mixed value?
                    ctx.emitter.instruction(&format!("b.ne {peeled}"));         // an ordinary cell already carries its concrete tag
                    ctx.emitter.instruction("mov x0, x10");                     // pass the nested wrapper to the peeling helper
                    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");     // peel nested wrappers to their concrete tag
                    ctx.emitter.label(&peeled);
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("mov r10, rax");                    // keep the cell across the fast tag load
                    ctx.emitter.instruction("mov eax, 8");                      // a null pointer unboxes to the null tag
                    ctx.emitter.instruction("test r10, r10");                   // is the boxed cell pointer null?
                    ctx.emitter.instruction(&format!("jz {peeled}"));           // stop once null already carries the tag
                    ctx.emitter.instruction("mov rax, QWORD PTR [r10]");        // read the concrete tag from the cell's first word
                    ctx.emitter.instruction("cmp rax, 7");                      // does this cell wrap another Mixed value?
                    ctx.emitter.instruction(&format!("jne {peeled}"));          // an ordinary cell already carries its concrete tag
                    ctx.emitter.instruction("mov rax, r10");                    // pass the nested wrapper to the peeling helper
                    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");     // peel nested wrappers to their concrete tag
                    ctx.emitter.label(&peeled);
                }
            }
            Ok(abi::int_result_reg(ctx.emitter).to_string())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{context} for PHP type {:?}",
            other
        ))),
    }
}

/// Emits a boolean result that is 1 when a boxed Mixed value's unboxed runtime tag is one
/// of `true_tags`, else 0. Backs the `is_array`/`is_object`/`is_scalar` kind predicates over
/// boxed Mixed/Union cells, where the concrete kind is only known at runtime.
pub(super) fn emit_mixed_tag_membership(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    true_tags: &[u8],
) -> Result<()> {
    let tag_reg = emit_concrete_mixed_tag(ctx, value, "mixed kind predicate")?;
    let true_label = ctx.next_label("mixed_kind_true");
    let done_label = ctx.next_label("mixed_kind_done");
    for &tag in true_tags {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {}, #{}", tag_reg, tag)); // compare the runtime tag against an accepted kind
                ctx.emitter.instruction(&format!("b.eq {}", true_label));       // accept the value when its runtime tag matches this kind
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {}, {}", tag_reg, tag));  // compare the runtime tag against an accepted kind
                ctx.emitter.instruction(&format!("je {}", true_label));         // accept the value when its runtime tag matches this kind
            }
        }
    }
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&true_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits a boolean result that is 1 when a callable or boxed Mixed value is a PHP `Closure`
/// object, and, with `accept_objects`, when it is any object.
///
/// A callable descriptor (a `callable` value, or Mixed runtime tag 10) is a Closure when it
/// carries an object handle. A function name or method array passed as a `callable` (`'strlen'`,
/// `[$obj, 'm']`, `'Cls::m'`) becomes an implicit descriptor without one: PHP still sees a string
/// or an array there, which is neither an object nor an instance of `Closure`. An eval callback
/// adapter wraps the original boxed value, so an eval closure keeps its identity through it. An
/// invokable object converted to a callable (descriptor kind `ObjectInvoke`) is an object, but
/// no Closure.
/// A boxed object (tag 6) is an object; whether it is a Closure is decided by the caller.
pub(super) fn emit_closure_identity(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    accept_objects: bool,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let true_label = ctx.next_label("closure_identity_true");
    let false_label = ctx.next_label("closure_identity_false");
    let done_label = ctx.next_label("closure_identity_done");
    match value_ty {
        PhpType::Callable => {
            ctx.load_value_to_reg(value, result)?;
            emit_descriptor_identity(ctx, result, accept_objects, &true_label, &false_label);
        }
        PhpType::Mixed | PhpType::Union(_) if matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) => {
            ctx.load_value_to_reg(value, result)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let payload = match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    if accept_objects {
                        ctx.emitter.instruction("cmp x0, #6");                  // runtime tag 6 is an object payload
                        ctx.emitter.instruction(&format!("b.eq {true_label}")); // accept any object
                    }
                    ctx.emitter.instruction("cmp x0, #10");                     // runtime tag 10 is a callable descriptor payload
                    ctx.emitter.instruction(&format!("b.ne {false_label}"));    // any other value is no Closure
                    "x1"
                }
                Arch::X86_64 => {
                    if accept_objects {
                        ctx.emitter.instruction("cmp rax, 6");                  // runtime tag 6 is an object payload
                        ctx.emitter.instruction(&format!("je {true_label}"));   // accept any object
                    }
                    ctx.emitter.instruction("cmp rax, 10");                     // runtime tag 10 is a callable descriptor payload
                    ctx.emitter.instruction(&format!("jne {false_label}"));     // any other value is no Closure
                    "rdi"
                }
            };
            emit_descriptor_identity(ctx, payload, accept_objects, &true_label, &false_label);
        }
        _ => abi::emit_jump(ctx.emitter, &false_label),
    }
    ctx.emitter.label(&true_label);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&false_label);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Branches to `is_closure` when the callable descriptor in `payload` is a Closure object, else
/// to `not_closure`. The integer result and argument registers are clobbered.
pub(super) fn emit_descriptor_closure_branch(
    ctx: &mut FunctionContext<'_>,
    payload: &str,
    is_closure: &str,
    not_closure: &str,
) {
    emit_descriptor_identity(ctx, payload, false, is_closure, not_closure);
}

/// Branches to `true_label` when the callable descriptor in `payload` is a Closure object (or,
/// with `accept_objects`, any object), else to `false_label`.
fn emit_descriptor_identity(
    ctx: &mut FunctionContext<'_>,
    payload: &str,
    accept_objects: bool,
    true_label: &str,
    false_label: &str,
) {
    use crate::codegen_support::callable_descriptor as desc;
    // A missed read leaves no descriptor to inspect: it is null, neither an object nor a Closure.
    desc::emit_branch_if_missing_descriptor(ctx.emitter, payload, false_label);
    let eval = ctx.module.required_runtime_features.eval_bridge;
    if !accept_objects && !eval {
        desc::emit_require_object_handle(ctx.emitter, payload, false_label);
        abi::emit_jump(ctx.emitter, true_label);
        return;
    }
    let no_handle = ctx.next_label("closure_identity_no_handle");
    desc::emit_require_object_handle(ctx.emitter, payload, &no_handle);
    abi::emit_jump(ctx.emitter, true_label);
    ctx.emitter.label(&no_handle);
    let (kind, wrapped) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    abi::emit_load_from_address(ctx.emitter, kind, payload, 0);
    if accept_objects {
        // -- an invokable object converted to a callable keeps its receiver, which is an object --
        let invoke = desc::CALLABLE_DESC_KIND_OBJECT_INVOKE;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {kind}, #{invoke}"));     // an invokable object's descriptor wraps that object
                ctx.emitter.instruction(&format!("b.eq {true_label}"));         // the callable is the object itself
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {kind}, {invoke}"));      // an invokable object's descriptor wraps that object
                ctx.emitter.instruction(&format!("je {true_label}"));           // the callable is the object itself
            }
        }
    }
    if !eval {
        abi::emit_jump(ctx.emitter, false_label);
        return;
    }
    // -- an eval callback adapter: ask about the boxed value it wraps --
    let (context_offset, value_offset) = crate::codegen::eval_callable_helpers::eval_callback_adapter_capture_offsets();
    let adapter = desc::CALLABLE_DESC_KIND_CALLBACK_ADAPTER;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {kind}, #{adapter}"));        // only an eval callback adapter wraps another value
            ctx.emitter.instruction(&format!("b.ne {false_label}"));            // any other descriptor without a handle is no object
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {kind}, {adapter}"));         // only an eval callback adapter wraps another value
            ctx.emitter.instruction(&format!("jne {false_label}"));             // any other descriptor without a handle is no object
        }
    }
    abi::emit_load_from_address(ctx.emitter, wrapped, payload, value_offset);
    if accept_objects {
        abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), wrapped);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #6");                          // the wrapped eval callback is an object
                ctx.emitter.instruction(&format!("b.eq {true_label}"));         // an eval closure or invokable object is an object
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("cmp rax, 6");                          // the wrapped eval callback is an object
                ctx.emitter.instruction(&format!("je {true_label}"));           // an eval closure or invokable object is an object
            }
        }
        abi::emit_jump(ctx.emitter, false_label);
        return;
    }
    let target = ctx.emitter.target;
    abi::emit_load_from_address(ctx.emitter, abi::int_arg_reg_name(target, 0), payload, context_offset);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), wrapped);
    let (label, len) = ctx.data.add_string(b"Closure");
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 2), &label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), len as i64);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 4), 0);
    let symbol = target.extern_symbol("__elephc_eval_object_is_a");
    abi::emit_call_label(ctx.emitter, &symbol);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, true_label);
    abi::emit_jump(ctx.emitter, false_label);
}

/// Emits an integer nonzero check into the canonical integer result register.
pub(in crate::codegen::lower_inst) fn emit_int_result_nonzero_bool(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare the integer truthiness operand against zero
            ctx.emitter.instruction("cset x0, ne");                             // materialize nonzero integer truthiness as boolean 1
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // compare the integer truthiness operand against zero
            ctx.emitter.instruction("setne al");                                // materialize nonzero integer truthiness in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the truthiness byte into the integer result register
        }
    }
}

/// Emits a float nonzero check into the canonical integer result register.
///
/// PHP treats every float except `0.0`/`-0.0` as truthy, and that INCLUDES `NAN`
/// (`var_dump((bool)NAN)` prints `bool(true)` on every supported version). Both arms below
/// have to say so, which takes explicit work only on x86_64 — see
/// `emit_x86_64_float_nonzero_from_flags`.
///
/// Under `--php-version 8.5` the coercion is also REPORTED, so a NAN probe runs first; see
/// `emit_nan_bool_coercion_probe`.
pub(in crate::codegen::lower_inst) fn emit_float_result_nonzero_bool(ctx: &mut FunctionContext<'_>) {
    emit_nan_bool_coercion_probe(ctx);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // AArch64 `fcmp` reports unordered as `N=0 Z=0 C=1 V=1`, so `ne` (Z==0) already
            // answers true for a NAN. No parity fixup is needed on this arch.
            ctx.emitter.instruction("fcmp d0, #0.0");                           // compare the float truthiness operand against zero
            ctx.emitter.instruction("cset x0, ne");                             // materialize nonzero float truthiness as boolean 1
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xorpd xmm1, xmm1");                        // materialize a zero float register for comparison
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare the float truthiness operand against zero
            emit_x86_64_float_nonzero_from_flags(ctx);
            ctx.emitter.instruction("movzx rax, al");                           // widen the truthiness byte into the integer result register
        }
    }
}

/// Materializes "this float is not zero" from x86_64 `ucomisd` flags, counting NAN as nonzero.
///
/// `ucomisd` sets `ZF=PF=CF=1` for an UNORDERED compare, so a bare `setne al` reads a NAN as
/// EQUAL to zero and answers `false` — the exact inverse of PHP, and of what the AArch64 arm
/// produces from the same source. Folding `PF` back in with `or` restores `(bool)NAN === true`
/// and leaves every ordered comparison untouched (`PF=0` there). This mirrors the `!=` branch of
/// `comparisons::emit_x86_64_float_equality_result`, which had the fixup from the start.
fn emit_x86_64_float_nonzero_from_flags(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.instruction("setne al");                                        // materialize ordered nonzero float truthiness in the low byte
    ctx.emitter.instruction("setp r10b");                                       // materialize whether the comparison was unordered (a NAN)
    ctx.emitter.instruction("or al, r10b");                                     // PHP counts NAN as truthy, so merge the unordered case in
}

/// Emits PHP 8.5's `unexpected NAN value was coerced to bool` probe ahead of a float
/// truthiness materialization.
///
/// Emits nothing at all on pre-8.5 profiles, where php-src coerces NAN silently — verified
/// against php 8.2.31 (no warning) and php 8.5.6 (warning at every coercion site).
///
/// The probe is deliberately placed at the MATERIALIZATION site rather than at the value's
/// definition, because php-src warns once per coercion REACHED: a `while ($nan)` header that
/// runs two condition checks warns twice, and a NAN that is never coerced never warns.
pub(super) fn emit_nan_bool_coercion_probe(ctx: &mut FunctionContext<'_>) {
    if !crate::codegen_support::runtime::nan_bool_coercion_warning_enabled() {
        return;
    }
    let skip_label = ctx.next_label("nan_bool_warn_skip");
    crate::codegen_support::runtime::emit_nan_bool_coercion_probe_guard(ctx.emitter, &skip_label);
    emit_publish_location_preserving_scratch(ctx);
    crate::codegen_support::runtime::emit_nan_bool_coercion_probe_call(ctx.emitter, &skip_label);
}

/// Publishes this site's `FILE`/`LINE` for the NAN warning about to be raised, on the NAN path
/// only. The shared warning helper has no source position of its own, and the last published
/// call site is not the coercion's line (`echo f()` reported the line of the previous call).
///
/// The location stores borrow two scratch registers the surrounding lowering may keep values in,
/// so both are saved around them; the float being coerced stays in `d0` / `xmm0`.
fn emit_publish_location_preserving_scratch(ctx: &mut FunctionContext<'_>) {
    // The publication clobbers the integer result register and the two store scratches.
    let (result, first, second) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x9", "x10"),
        Arch::X86_64 => ("rax", "r10", "r11"),
    };
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg_pair(ctx.emitter, first, second);
    super::core_builtins::publish_current_site(ctx);
    abi::emit_pop_reg_pair(ctx.emitter, first, second);
    abi::emit_pop_reg(ctx.emitter, result);
}

/// Emits PHP 8.5's `unexpected NAN value was coerced to string` probe ahead of a float's
/// `__rt_ftoa`, with the float already in `d0` / `xmm0`. Like the bool probe it emits nothing
/// on pre-8.5 profiles and warns once per conversion reached.
pub(super) fn emit_nan_string_coercion_probe(ctx: &mut FunctionContext<'_>) {
    if !crate::codegen_support::runtime::nan_bool_coercion_warning_enabled() {
        return;
    }
    let skip_label = ctx.next_label("nan_string_warn_skip");
    crate::codegen_support::runtime::emit_nan_string_coercion_probe_guard(ctx.emitter, &skip_label);
    emit_publish_location_preserving_scratch(ctx);
    crate::codegen_support::runtime::emit_nan_string_coercion_probe_call(ctx.emitter, &skip_label);
}

/// Emits PHP string truthiness, where `""` and `"0"` are false.
pub(super) fn emit_string_truthiness(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let true_label = ctx.next_label("str_truthy_true");
    let done_label = ctx.next_label("str_truthy_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(value, "x1", "x2")?;
            ctx.emitter.instruction("mov x0, #0");                              // default string truthiness to false
            ctx.emitter.instruction(&format!("cbz x2, {}", done_label));        // empty strings are false
            ctx.emitter.instruction("cmp x2, #1");                              // detect the one-byte special case for string "0"
            ctx.emitter.instruction(&format!("b.ne {}", true_label));           // multi-byte non-empty strings are truthy
            ctx.emitter.instruction("ldrb w10, [x1]");                          // load the only byte for the PHP string "0" check
            ctx.emitter.instruction("cmp w10, #48");                            // compare the byte against ASCII '0'
            ctx.emitter.instruction("cset x0, ne");                             // one-byte strings are truthy unless that byte is '0'
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the generic truthy case
            ctx.emitter.label(&true_label);
            ctx.emitter.instruction("mov x0, #1");                              // mark non-empty non-"0" strings as truthy
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(value, "r10", "r11")?;
            ctx.emitter.instruction("mov rax, 0");                              // default string truthiness to false
            ctx.emitter.instruction("test r11, r11");                           // test whether the string length is zero
            ctx.emitter.instruction(&format!("je {}", done_label));             // empty strings are false
            ctx.emitter.instruction("cmp r11, 1");                              // detect the one-byte special case for string "0"
            ctx.emitter.instruction(&format!("jne {}", true_label));            // multi-byte non-empty strings are truthy
            ctx.emitter.instruction("movzx ecx, BYTE PTR [r10]");               // load the only byte for the PHP string "0" check
            ctx.emitter.instruction("cmp ecx, 48");                             // compare the byte against ASCII '0'
            ctx.emitter.instruction("setne al");                                // one-byte strings are truthy unless that byte is '0'
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the generic truthy case
            ctx.emitter.label(&true_label);
            ctx.emitter.instruction("mov rax, 1");                              // mark non-empty non-"0" strings as truthy
            ctx.emitter.label(&done_label);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::codegen::generate_user_asm_from_ir;
    use crate::codegen::platform::{AppleVariant, Arch, Platform, Target};
    use crate::ir::{Builder, Function, Immediate, IrHeapKind, IrType, Module, Op, Ownership, Terminator};
    use crate::types::PhpType;

    /// Raw object slots can carry a null miss marker, independently of the target ABI.
    #[test]
    fn object_truthiness_checks_null_on_every_supported_target() {
        let targets = [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target { platform: Platform::MacOS, arch: Arch::AArch64, apple_variant: AppleVariant::IOS },
            Target { platform: Platform::MacOS, arch: Arch::AArch64, apple_variant: AppleVariant::IOSSimulator },
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ];
        for target in targets {
            for op in [Op::IsTruthy, Op::Cast] {
                let mut module = Module::new(target);
                let mut function = Function::new("main".to_string(), IrType::I64, PhpType::Bool);
                function.flags.is_main = true;
                {
                    let mut builder = Builder::new(&mut function);
                    let entry = builder.create_named_block("entry", vec![]);
                    builder.set_entry(entry);
                    builder.position_at_end(entry);
                    let object = builder.emit(
                        Op::ConstNull, vec![], None, IrType::Heap(IrHeapKind::Object),
                        PhpType::Object("stdClass".to_string()), Ownership::NonHeap,
                    ).unwrap();
                    let immediate = (op == Op::Cast).then_some(Immediate::CastTarget(IrType::I64));
                    let truthy = builder.emit(
                        op, vec![object], immediate, IrType::I64, PhpType::Bool, Ownership::NonHeap,
                    ).unwrap();
                    builder.terminate(Terminator::Return { value: Some(truthy) });
                }
                module.add_function(function);
                let asm = generate_user_asm_from_ir(&module, false, false).unwrap();
                // The null check on a raw object slot is spelled `object_truthy_null` / `object_truthy_done`
                // now (it used to be a `*_is_null_container` stem); the contract is the same: a null
                // pointer reaches the falsy arm without being dereferenced.
                assert!(asm.contains("object_truthy_null"), "{target:?} {op:?}: {asm}");
                // Truthiness is no longer computed as "is null" then inverted (`eor x0, x0, #1`):
                // the null arm and the non-null arm each materialize their own result, so both
                // constants must be produced.
                let (truthy, falsy) = match target.arch {
                    Arch::AArch64 => ("mov x0, #1", "mov x0, #0"),
                    Arch::X86_64 => ("mov rax, 1", "xor eax, eax"),
                };
                assert!(asm.contains(truthy), "{target:?} {op:?}: missing the truthy arm: {asm}");
                assert!(
                    asm.contains(falsy) || asm.contains(&falsy.replace("xor eax, eax", "mov rax, 0")),
                    "{target:?} {op:?}: missing the falsy arm: {asm}"
                );
            }
        }
    }
}

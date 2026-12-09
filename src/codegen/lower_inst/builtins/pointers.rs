//! Purpose:
//! Lowers compiler-extension pointer builtins for the EIR backend.
//! Covers raw null materialization, null tests, address arithmetic, raw memory loads/stores,
//! and byte-exact string copies through runtime helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Pointer values are raw machine addresses in the integer result register.
//! - Float reads and writes move IEEE 754 singles or doubles through the float result register,
//!   widening or rounding at the boundary so PHP always sees a double.
//! - Numeric pointer builtins do not allocate, box, retain, or release PHP runtime values.
//! - String pointer builtins delegate allocation/copy semantics to the existing runtime helpers.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use crate::names::ir_global_symbol;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::{expect_operand, store_if_result};

/// Lowers `ptr(value)` by materializing the address of addressable local/global storage.
pub(crate) fn lower_ptr(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr", 1)?;
    let value = expect_operand(inst, 0)?;
    match pointer_source(ctx, value)? {
        PointerSource::Local { slot } => {
            ctx.materialize_local_storage_address(slot, abi::int_result_reg(ctx.emitter))?;
        }
        PointerSource::Global { symbol, bytes } => {
            ctx.data.add_comm(symbol.clone(), bytes);
            abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &symbol);
        }
        PointerSource::Null => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `ptr_null()` by materializing the raw null pointer sentinel.
pub(crate) fn lower_ptr_null(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_null", 0)?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    store_if_result(ctx, inst)
}

/// Lowers `ptr_is_null(pointer)` by comparing the raw pointer address to zero.
pub(crate) fn lower_ptr_is_null(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_is_null", 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_pointer_payload(ctx, pointer, "ptr_is_null")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare the raw pointer payload against the null address
            ctx.emitter.instruction("cset x0, eq");                             // return true only when the pointer payload is null
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // compare the raw pointer payload against the null address
            ctx.emitter.instruction("sete al");                                 // materialize the null test result in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the null test result to the integer result register
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `ptr_sizeof("type")` by materializing the checked static byte size.
pub(crate) fn lower_ptr_sizeof(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_sizeof", 1)?;
    let type_name = const_string_operand(ctx, expect_operand(inst, 0)?)?;
    let size = pointer_target_size(ctx, &type_name).ok_or_else(|| {
        CodegenIrError::unsupported(format!("ptr_sizeof type {:?}", type_name))
    })?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), size as i64);
    store_if_result(ctx, inst)
}

/// Lowers `ptr_offset(pointer, offset)` by adding a byte offset to a raw address.
pub(crate) fn lower_ptr_offset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_offset", 2)?;
    let pointer = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    load_pointer_payload(ctx, pointer, "ptr_offset")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    super::super::resolve_int_operand_to_result(ctx, offset, "ptr_offset offset")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x10, x0");                             // preserve the byte offset while restoring the base pointer
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("add x0, x0, x10");                         // compute the derived raw pointer address
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // preserve the byte offset while restoring the base pointer
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("add rax, r10");                            // compute the derived raw pointer address
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_callable_ptr($cb)` — the runtime value of a closure or
/// first-class callable already IS the raw pointer to its 64-byte descriptor, so
/// this is a bare identity load into the pointer result register.
///
/// Dynamic PHP callable forms are normalized into the same descriptor ABI: strings
/// select a static function/method descriptor, arrays select a static or receiver-
/// bound method descriptor, invokable objects bind `__invoke`, and boxed callable
/// descriptors preserve their existing payload.
pub(crate) fn lower_elephc_callable_ptr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_callable_ptr", 1)?;
    let value = expect_operand(inst, 0)?;
    match ctx.value_php_type(value)? {
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::Mixed | PhpType::Union(_) => {
            super::super::callables::emit_runtime_mixed_callable_descriptor_value(
                ctx,
                value,
                "__elephc_callable_ptr",
                false,
                crate::strict_php::is_enabled(),
            )?;
        }
        PhpType::Str => {
            let result_reg = abi::int_result_reg(ctx.emitter).to_string();
            super::super::callables::emit_runtime_string_descriptor_value(
                ctx,
                value,
                &result_reg,
                "__elephc_callable_ptr",
                crate::strict_php::is_enabled(),
            )?;
        }
        PhpType::Array(element)
            if matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Str) =>
        {
            super::super::callables::emit_runtime_callable_array_descriptor_value(
                ctx,
                value,
                "__elephc_callable_ptr",
            )?;
        }
        PhpType::Object(class_name) => {
            super::super::callables::emit_invokable_object_descriptor_value(
                ctx,
                value,
                &class_name,
                "__elephc_callable_ptr",
            )?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "__elephc_callable_ptr requires a PHP callable value, got {:?}",
                other
            )));
        }
    }
    store_if_result(ctx, inst)
}

/// Returns the runtime callable names a declared `callable` may resolve: functions the
/// program declares (not compiler preludes), static methods (`class::method`), and the
/// function names written as literals where a declared callable keeps the string.
fn declared_callable_runtime_names(ctx: &FunctionContext<'_>) -> Vec<String> {
    let key = |name: &str| crate::names::php_symbol_key(name.trim_start_matches('\\'));
    let mut names: Vec<String> = ctx.module.declared_callable_names.iter().map(|name| key(name)).collect();
    names.extend(
        ctx.module
            .functions
            .iter()
            .filter(|function| {
                !function.flags.is_internal && !function.flags.is_synthetic && !function.flags.is_main
            })
            .map(|function| key(&function.name)),
    );
    for (class_name, info) in &ctx.module.class_infos {
        names.extend(info.static_methods.keys().map(|method| key(&format!("{class_name}::{method}"))));
    }
    names.sort();
    names.dedup();
    names
}

/// Lowers `__elephc_normalize_callable($cb)` into an owned callable descriptor.
///
/// Static descriptors tolerate retains as persistent values, while runtime descriptors
/// selected from an existing `Callable` or boxed callable need one additional owner for
/// the returned value. Fresh receiver-bound descriptors already start with one owner.
pub(crate) fn lower_elephc_normalize_callable(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_normalize_callable", 1)?;
    let value = expect_operand(inst, 0)?;
    if let Some(Immediate::Bool(dynamic)) = inst.immediate {
        super::super::callables::emit_factory_callable_descriptor(ctx, value, dynamic)?;
        return store_if_result(ctx, inst);
    }
    if let Some(Immediate::DeclaredCallableFactory(dynamic)) = inst.immediate {
        // The factory resolves a declared `callable` among the same names as invoking it, so it
        // links no wrapper for a builtin named only at run time and raises the same named Error.
        ctx.declared_callable_candidates = Some(declared_callable_runtime_names(ctx));
        let lowered = super::super::callables::emit_factory_callable_descriptor(ctx, value, dynamic);
        ctx.declared_callable_candidates = None;
        lowered?;
        return store_if_result(ctx, inst);
    }
    match ctx.value_php_type(value)? {
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Callable);
        }
        PhpType::Mixed | PhpType::Union(_) => {
            // A boxed null keeps being null. An untyped parameter the checker specialized to
            // `callable` from another call site still receives null from this one (Laravel's
            // `Arr::sort($array, $callback = null)` forwards it to `Collection::sortBy()`), and
            // PHP hands it over untouched; normalizing it fataled "mixed value is not callable".
            let null_label = ctx.next_label("normalize_callable_null");
            let done_label = ctx.next_label("normalize_callable_done");
            let wrong_label = ctx.next_label("normalize_callable_wrong_type");
            // A declared `callable` parameter carries php's whole TypeError text around the
            // runtime type word (`prefix\0suffix`): null and every scalar is refused with it, and
            // an unresolvable string or array throws it too. An inferred one (no diagnostic)
            // keeps the null pass-through above.
            let diagnostic = normalize_callable_diagnostic(ctx, inst);
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            if diagnostic.is_some() {
                // string (1), indexed (4) and associative (5) arrays, objects (6) and compiled
                // descriptors (10) may name a callable; every other tag never can. One bit test
                // over the tag: 1 | 4 | 5 | 6 | 10 = 0x472.
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("cmp x0, #10");                 // tags above 10 never name a callable
                        ctx.emitter.instruction(&format!("b.hi {}", wrong_label)); // null and scalars are php's TypeError
                        ctx.emitter.instruction("mov x2, #0x472");              // bit set of the tags that may name a callable
                        ctx.emitter.instruction("lsr x2, x2, x0");              // move this tag's bit to bit zero
                        ctx.emitter.instruction("and x2, x2, #1");              // isolate it
                        ctx.emitter.instruction(&format!("cbz x2, {}", wrong_label)); // not a candidate tag: TypeError
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction("cmp rax, 10");                 // tags above 10 never name a callable
                        ctx.emitter.instruction(&format!("ja {}", wrong_label)); // null and scalars are php's TypeError
                        ctx.emitter.instruction("mov rcx, 0x472");              // bit set of the tags that may name a callable
                        ctx.emitter.instruction("bt rcx, rax");                 // is this tag's bit set?
                        ctx.emitter.instruction(&format!("jnc {}", wrong_label)); // not a candidate tag: TypeError
                    }
                }
            } else {
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("cmp x0, #8");                  // is the boxed value php null?
                        abi::emit_branch_if_equal_wide(ctx.emitter, &null_label); // null stays the callable null sentinel
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction("cmp rax, 8");                  // is the boxed value php null?
                        ctx.emitter.instruction(&format!("je {}", null_label)); // null stays the callable null sentinel
                    }
                }
            }
            // The resolver stays the SHARED one (its refusal text cannot carry a per-site
            // message without giving up the sharing): a string or array no callable answers
            // still ends in its fatal, while null and every scalar already threw above.
            // A declared `callable` resolves a runtime name among user functions, static
            // methods and the literal names bound to declared callables, so its conversion
            // does not emit a wrapper for every builtin.
            if inst.immediate == Some(crate::ir::Immediate::DeclaredCallableNames) {
                ctx.declared_callable_candidates = Some(declared_callable_runtime_names(ctx));
            }
            let lowered = super::super::callables::emit_scoped_runtime_mixed_callable_descriptor_value(
                ctx,
                value,
                "__elephc_normalize_callable",
            );
            ctx.declared_callable_candidates = None;
            lowered?;
            abi::emit_jump(ctx.emitter, &done_label);
            if let Some((prefix, suffix)) = &diagnostic {
                super::arrays::union_type_guard::emit_mixed_wrong_tag_type_error_dispatch(
                    ctx,
                    &wrong_label,
                    &|given| format!("{prefix}{given}{suffix}"),
                );
            }
            ctx.emitter.label(&null_label);
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen_support::sentinels::NULL_SENTINEL,
            );
            ctx.emitter.label(&done_label);
        }
        PhpType::Str => {
            let result_reg = abi::int_result_reg(ctx.emitter).to_string();
            super::super::callables::emit_runtime_string_descriptor_value(
                ctx,
                value,
                &result_reg,
                "__elephc_normalize_callable",
                crate::strict_php::is_enabled(),
            )?;
        }
        PhpType::Array(element)
            if matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Str) =>
        {
            super::super::callables::emit_runtime_callable_array_descriptor_value(
                ctx,
                value,
                "__elephc_normalize_callable",
            )?;
        }
        PhpType::Object(class_name) => {
            super::super::callables::emit_invokable_object_descriptor_value(
                ctx,
                value,
                &class_name,
                "__elephc_normalize_callable",
            )?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "__elephc_normalize_callable requires a PHP callable value, got {:?}",
                other
            )));
        }
    }
    store_if_result(ctx, inst)
}

/// Splits the `prefix\0suffix` TypeError text a declared `callable` parameter's normalization
/// carries around the runtime type word, or `None` when the callable is only inferred.
fn normalize_callable_diagnostic(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Option<(String, String)> {
    let Some(Immediate::Data(data)) = inst.immediate.as_ref() else {
        return None;
    };
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .and_then(|template| template.split_once('\0'))
        .map(|(prefix, suffix)| (prefix.to_string(), suffix.to_string()))
}

/// Lowers `__elephc_pdo_adapter_addr($kind)` — materializes the GOT address of the
/// shared codegen PDO callback adapter selected by the constant `$kind`
/// (0 = collation, 1 = scalar user function, 2 = aggregate step, 3 = aggregate
/// finalize). The bridge stores this address per registration and calls it back with
/// the database-provided arguments, so no bridge extern references a `__rt_*` symbol
/// directly.
///
/// The adapter is an external runtime symbol (emitted in the runtime `.text`
/// section, gated by `RuntimeFeatures::pdo_udf`), so its address is taken through
/// the GOT rather than a same-section page relocation.
pub(crate) fn lower_elephc_pdo_adapter_addr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_pdo_adapter_addr", 1)?;
    let kind = const_i64_operand(ctx, expect_operand(inst, 0)?)?;
    let symbol = match kind {
        0 => "__rt_pdo_call_collation",
        1 => "__rt_pdo_call_scalar",
        2 => "__rt_pdo_call_agg_step",
        3 => "__rt_pdo_call_agg_final",
        _ => {
            return Err(CodegenIrError::unsupported(format!(
                "__elephc_pdo_adapter_addr has no adapter for kind {}",
                kind
            )));
        }
    };
    // `__rt_pdo_call_collation` is a raw runtime assembly label emitted verbatim by
    // `label_global` (like every other `__rt_*` helper), NOT a C symbol — so it must
    // be referenced without the platform's leading-underscore mangling that
    // `Target::extern_symbol` would add on Mach-O. Take its address through the GOT
    // (the helper lives in the separately-assembled runtime object).
    abi::emit_extern_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), symbol);
    store_if_result(ctx, inst)
}

/// Lowers `ptr_get(pointer)` by reading one machine word through a checked pointer.
pub(crate) fn lower_ptr_get(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_read(ctx, inst, "ptr_get", PointerWidth::Word64)
}

/// Lowers `ptr_set(pointer, value)` by writing one machine word through a checked pointer.
pub(crate) fn lower_ptr_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_write(ctx, inst, "ptr_set", PointerWidth::Word64, WordValuePolicy::Word)
}

/// Lowers `ptr_read8(pointer)` by reading one unsigned byte through a checked pointer.
pub(crate) fn lower_ptr_read8(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_read(ctx, inst, "ptr_read8", PointerWidth::Byte)
}

/// Lowers `ptr_read16(pointer)` by reading one unsigned 16-bit word through a checked pointer.
pub(crate) fn lower_ptr_read16(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_read(ctx, inst, "ptr_read16", PointerWidth::Half)
}

/// Lowers `ptr_read32(pointer)` by reading one unsigned 32-bit word through a checked pointer.
pub(crate) fn lower_ptr_read32(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_read(ctx, inst, "ptr_read32", PointerWidth::Word32)
}

/// Lowers `ptr_read_f32(pointer)` by reading one IEEE 754 single through a checked pointer as a PHP float.
pub(crate) fn lower_ptr_read_f32(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_float_read(ctx, inst, "ptr_read_f32", FloatWidth::Single)
}

/// Lowers `ptr_read_f64(pointer)` by reading one IEEE 754 double through a checked pointer as a PHP float.
pub(crate) fn lower_ptr_read_f64(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_float_read(ctx, inst, "ptr_read_f64", FloatWidth::Double)
}

/// Lowers `ptr_write_f32(pointer, value)` by rounding the value to an IEEE 754 single and storing it.
pub(crate) fn lower_ptr_write_f32(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_float_write(ctx, inst, "ptr_write_f32", FloatWidth::Single)
}

/// Lowers `ptr_write_f64(pointer, value)` by storing the value as an IEEE 754 double.
pub(crate) fn lower_ptr_write_f64(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_float_write(ctx, inst, "ptr_write_f64", FloatWidth::Double)
}

/// IEEE 754 width for raw pointer float reads and writes.
#[derive(Clone, Copy)]
enum FloatWidth {
    Single,
    Double,
}

/// Lowers a raw pointer float read after validating the pointer against null.
fn lower_pointer_float_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    width: FloatWidth,
) -> Result<()> {
    ensure_arg_count(inst, name, 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_checked_pointer(ctx, pointer, name)?;
    emit_float_width_load(ctx, width);
    store_if_result(ctx, inst)
}

/// Lowers a raw pointer float write after validating the destination pointer against null.
fn lower_pointer_float_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    width: FloatWidth,
) -> Result<()> {
    ensure_arg_count(inst, name, 2)?;
    let pointer = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    load_checked_pointer(ctx, pointer, name)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    materialize_float_value(ctx, value, name)?;
    emit_float_width_store(ctx, width);
    emit_void_result(ctx);
    store_if_result(ctx, inst)
}

/// Materializes an EIR value as a PHP double in the float result register for a pointer store.
fn materialize_float_value(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    name: &str,
) -> Result<()> {
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            Ok(())
        }
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
            abi::emit_int_result_to_float_result(ctx.emitter);
            Ok(())
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            abi::emit_int_result_to_float_result(ctx.emitter);
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) => {
            super::super::load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} value PHP type {:?}",
            name,
            other
        ))),
    }
}

/// Emits the target-specific float load for a raw pointer, widening a single to the PHP double.
fn emit_float_width_load(ctx: &mut FunctionContext<'_>, width: FloatWidth) {
    match (ctx.emitter.target.arch, width) {
        (Arch::AArch64, FloatWidth::Single) => {
            ctx.emitter.instruction("ldr s0, [x0]");                            // load one IEEE 754 single through the checked pointer
            abi::emit_float_result_single_to_double(ctx.emitter);
        }
        (Arch::AArch64, FloatWidth::Double) => {
            ctx.emitter.instruction("ldr d0, [x0]");                            // load one IEEE 754 double through the checked pointer as a PHP float
        }
        (Arch::X86_64, FloatWidth::Single) => {
            ctx.emitter.instruction("movss xmm0, DWORD PTR [rax]");             // load one IEEE 754 single through the checked pointer
            abi::emit_float_result_single_to_double(ctx.emitter);
        }
        (Arch::X86_64, FloatWidth::Double) => {
            ctx.emitter.instruction("movsd xmm0, QWORD PTR [rax]");             // load one IEEE 754 double through the checked pointer as a PHP float
        }
    }
}

/// Emits the target-specific float store for a raw pointer; the pointer is popped from the stack.
fn emit_float_width_store(ctx: &mut FunctionContext<'_>, width: FloatWidth) {
    match (ctx.emitter.target.arch, width) {
        (Arch::AArch64, FloatWidth::Single) => {
            abi::emit_float_result_double_to_single(ctx.emitter);
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("str s0, [x0]");                            // store the rounded IEEE 754 single through the checked pointer
        }
        (Arch::AArch64, FloatWidth::Double) => {
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("str d0, [x0]");                            // store the PHP double as an IEEE 754 double through the checked pointer
        }
        (Arch::X86_64, FloatWidth::Single) => {
            abi::emit_float_result_double_to_single(ctx.emitter);
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("movss DWORD PTR [rax], xmm0");             // store the rounded IEEE 754 single through the checked pointer
        }
        (Arch::X86_64, FloatWidth::Double) => {
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("movsd QWORD PTR [rax], xmm0");             // store the PHP double as an IEEE 754 double through the checked pointer
        }
    }
}

/// Lowers `ptr_read_string(pointer, length)` by copying raw bytes into an owned PHP string.
pub(crate) fn lower_ptr_read_string(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_read_string", 2)?;
    let pointer = expect_operand(inst, 0)?;
    let length = expect_operand(inst, 1)?;
    load_checked_pointer(ctx, pointer, "ptr_read_string")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    // A length bound only on one branch of the top level (`if (..) { $n = f(); ptr_read_string($p, $n); }`)
    // lives in a slot typed `int|null` or Mixed: convert it the way php converts an int argument.
    super::strings::load_as_int(ctx, length, "ptr_read_string length")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // pass the requested byte length to the runtime string-copy helper
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdx, rax");                            // pass the requested byte length to the runtime string-copy helper
            abi::emit_pop_reg(ctx.emitter, "rax");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_ptr_read_string");
    store_if_result(ctx, inst)
}

/// Lowers `ptr_write8(pointer, value)` by writing one byte through a checked pointer.
pub(crate) fn lower_ptr_write8(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_write(ctx, inst, "ptr_write8", PointerWidth::Byte, WordValuePolicy::IntOnly)
}

/// Lowers `ptr_write16(pointer, value)` by writing one 16-bit word through a checked pointer.
pub(crate) fn lower_ptr_write16(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_write(ctx, inst, "ptr_write16", PointerWidth::Half, WordValuePolicy::IntOnly)
}

/// Lowers `ptr_write32(pointer, value)` by writing one 32-bit word through a checked pointer.
pub(crate) fn lower_ptr_write32(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_pointer_write(ctx, inst, "ptr_write32", PointerWidth::Word32, WordValuePolicy::IntOnly)
}

/// Lowers `ptr_write_string(pointer, string)` by copying PHP string bytes into raw memory.
pub(crate) fn lower_ptr_write_string(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ptr_write_string", 2)?;
    let pointer = expect_operand(inst, 0)?;
    let string = expect_operand(inst, 1)?;
    load_checked_pointer(ctx, pointer, "ptr_write_string")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(string, ptr_reg, len_reg)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_ptr_write_string");
    store_if_result(ctx, inst)
}

/// Returns the literal string payload for a `ConstStr` operand.
fn const_string_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<String> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(
            "ptr_sizeof with non-literal type name",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if inst_ref.op != Op::ConstStr {
        return Err(CodegenIrError::unsupported(
            "ptr_sizeof with non-literal type name",
        ));
    }
    let Some(Immediate::Data(data)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "ptr_sizeof string literal has no data id",
        ));
    };
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .cloned()
        .map(|value| crate::names::literal_symbol_name(&value).unwrap_or(value))
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))
}

/// Returns the literal `i64` payload for a required `ConstI64` operand.
///
/// Used by `__elephc_pdo_adapter_addr` to select the adapter symbol at compile
/// time; a non-constant kind is a malformed-module error because the prelude always
/// passes a literal.
fn const_i64_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<i64> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::invalid_module(
            "__elephc_pdo_adapter_addr kind must be a constant integer literal",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if inst_ref.op != Op::ConstI64 {
        return Err(CodegenIrError::invalid_module(
            "__elephc_pdo_adapter_addr kind must be a constant integer literal",
        ));
    }
    match inst_ref.immediate {
        Some(Immediate::I64(literal)) => Ok(literal),
        _ => Err(CodegenIrError::invalid_module(
            "__elephc_pdo_adapter_addr kind literal has no i64 immediate",
        )),
    }
}

/// Addressable storage source accepted by the `ptr()` builtin.
enum PointerSource {
    Local { slot: LocalSlotId },
    Global { symbol: String, bytes: usize },
    Null,
}

/// Resolves the lowered `ptr()` operand back to addressable storage metadata.
fn pointer_source(ctx: &FunctionContext<'_>, value: ValueId) -> Result<PointerSource> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(PointerSource::Null);
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    match inst_ref.op {
        Op::LoadLocal | Op::LoadRefCell => {
            let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
                return Err(CodegenIrError::invalid_module(
                    "ptr() local load has no local slot",
                ));
            };
            Ok(PointerSource::Local { slot })
        }
        Op::LoadGlobal => {
            let Some(Immediate::GlobalName(data)) = inst_ref.immediate else {
                return Err(CodegenIrError::invalid_module(
                    "ptr() global load has no global name",
                ));
            };
            let name = ctx.global_name_data(data)?;
            let symbol = ir_global_symbol(name);
            let bytes = ctx.value_php_type(value)?.codegen_repr().stack_size().max(8);
            Ok(PointerSource::Global { symbol, bytes })
        }
        _ => Ok(PointerSource::Null),
    }
}

/// Computes the byte size for a checked pointer target type name.
fn pointer_target_size(ctx: &FunctionContext<'_>, type_name: &str) -> Option<usize> {
    match type_name {
        "int" | "integer" => Some(8),
        "float" | "double" | "real" => Some(8),
        "bool" | "boolean" => Some(8),
        "string" => Some(16),
        "ptr" | "pointer" => Some(8),
        class_name => ctx
            .module
            .class_infos
            .get(class_name)
            .map(|info| {
                let dynamic_slot = if info.has_property_hash_storage() { 8 } else { 0 };
                8 + info.properties.len() * 16 + dynamic_slot
            })
            .or_else(|| {
                ctx.module
                    .extern_class_infos
                    .get(class_name)
                    .map(|info| info.total_size)
            })
            .or_else(|| {
                ctx.module
                    .packed_class_infos
                    .get(class_name)
                    .map(|info| info.total_size)
            }),
    }
}

/// Native integer width for raw pointer memory reads and writes.
#[derive(Clone, Copy)]
enum PointerWidth {
    Byte,
    Half,
    Word32,
    Word64,
}

/// Controls which PHP value types a pointer write builtin can materialize as a raw word.
#[derive(Clone, Copy)]
enum WordValuePolicy {
    IntOnly,
    Word,
}

/// Lowers a raw pointer memory read after validating the pointer against null.
fn lower_pointer_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    width: PointerWidth,
) -> Result<()> {
    ensure_arg_count(inst, name, 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_checked_pointer(ctx, pointer, name)?;
    emit_width_load(ctx, width);
    store_if_result(ctx, inst)
}

/// Lowers a raw pointer memory write after validating the destination pointer against null.
fn lower_pointer_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    width: PointerWidth,
    policy: WordValuePolicy,
) -> Result<()> {
    ensure_arg_count(inst, name, 2)?;
    let pointer = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    load_checked_pointer(ctx, pointer, name)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    materialize_word_value(ctx, value, name, policy)?;
    emit_width_store(ctx, width);
    emit_void_result(ctx);
    store_if_result(ctx, inst)
}

/// Loads a pointer operand, validates its type, and aborts at runtime if it is null.
fn load_checked_pointer(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    name: &str,
) -> Result<()> {
    load_pointer_payload(ctx, value, name)?;
    abi::emit_call_label(ctx.emitter, "__rt_ptr_check_nonnull");
    Ok(())
}

/// Loads a pointer operand into the canonical integer result register.
fn load_pointer_payload(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    name: &str,
) -> Result<()> {
    match ctx.load_value_to_result(value)?.codegen_repr() {
        PhpType::Pointer(_) => Ok(()),
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            emit_mixed_payload_to_result(ctx);
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} for pointer PHP type {:?}",
            name,
            other
        ))),
    }
}

/// Moves the low payload word returned by `__rt_mixed_unbox` into the pointer result register.
fn emit_mixed_payload_to_result(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // use the unboxed Mixed low word as the raw pointer payload
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // use the unboxed Mixed low word as the raw pointer payload
        }
    }
}

/// Materializes an EIR value as the raw word payload for a pointer store.
fn materialize_word_value(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    name: &str,
    policy: WordValuePolicy,
) -> Result<()> {
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
            Ok(())
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            Ok(())
        }
        PhpType::Void | PhpType::Never if matches!(policy, WordValuePolicy::Word) => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            Ok(())
        }
        // A packed record address (a buffer element or nested record read) is one pointer word.
        PhpType::Pointer(_) | PhpType::Packed(_) if matches!(policy, WordValuePolicy::Word) => {
            ctx.load_value_to_result(value)?;
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) if matches!(policy, WordValuePolicy::Word) => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            emit_mixed_payload_to_result(ctx);
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} value PHP type {:?}",
            name,
            other
        ))),
    }
}

/// Emits the target-specific load for a raw pointer memory width.
fn emit_width_load(ctx: &mut FunctionContext<'_>, width: PointerWidth) {
    match (ctx.emitter.target.arch, width) {
        (Arch::AArch64, PointerWidth::Byte) => {
            ctx.emitter.instruction("ldrb w0, [x0]");                           // load one unsigned byte and zero-extend it as a PHP integer
        }
        (Arch::AArch64, PointerWidth::Half) => {
            ctx.emitter.instruction("ldrh w0, [x0]");                           // load one unsigned 16-bit word and zero-extend it as a PHP integer
        }
        (Arch::AArch64, PointerWidth::Word32) => {
            ctx.emitter.instruction("ldr w0, [x0]");                            // load one unsigned 32-bit word and zero-extend it as a PHP integer
        }
        (Arch::AArch64, PointerWidth::Word64) => {
            ctx.emitter.instruction("ldr x0, [x0]");                            // load one machine word as a PHP integer
        }
        (Arch::X86_64, PointerWidth::Byte) => {
            ctx.emitter.instruction("movzx eax, BYTE PTR [rax]");               // load one unsigned byte and zero-extend it as a PHP integer
        }
        (Arch::X86_64, PointerWidth::Half) => {
            ctx.emitter.instruction("movzx eax, WORD PTR [rax]");               // load one unsigned 16-bit word and zero-extend it as a PHP integer
        }
        (Arch::X86_64, PointerWidth::Word32) => {
            ctx.emitter.instruction("mov eax, DWORD PTR [rax]");                // load one unsigned 32-bit word and zero-extend it as a PHP integer
        }
        (Arch::X86_64, PointerWidth::Word64) => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // load one machine word as a PHP integer
        }
    }
}

/// Emits the target-specific store for a raw pointer memory width.
fn emit_width_store(ctx: &mut FunctionContext<'_>, width: PointerWidth) {
    match (ctx.emitter.target.arch, width) {
        (Arch::AArch64, PointerWidth::Byte) => {
            ctx.emitter.instruction("mov w10, w0");                             // preserve the low byte payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("strb w10, [x0]");                          // store one byte through the checked pointer
        }
        (Arch::AArch64, PointerWidth::Half) => {
            ctx.emitter.instruction("mov w10, w0");                             // preserve the low 16-bit payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("strh w10, [x0]");                          // store one 16-bit word through the checked pointer
        }
        (Arch::AArch64, PointerWidth::Word32) => {
            ctx.emitter.instruction("mov w10, w0");                             // preserve the low 32-bit payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("str w10, [x0]");                           // store one 32-bit word through the checked pointer
        }
        (Arch::AArch64, PointerWidth::Word64) => {
            ctx.emitter.instruction("mov x10, x0");                             // preserve the machine-word payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("str x10, [x0]");                           // store one machine word through the checked pointer
        }
        (Arch::X86_64, PointerWidth::Byte) => {
            ctx.emitter.instruction("mov cl, al");                              // preserve the low byte payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov BYTE PTR [rax], cl");                  // store one byte through the checked pointer
        }
        (Arch::X86_64, PointerWidth::Half) => {
            ctx.emitter.instruction("mov cx, ax");                              // preserve the low 16-bit payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov WORD PTR [rax], cx");                  // store one 16-bit word through the checked pointer
        }
        (Arch::X86_64, PointerWidth::Word32) => {
            ctx.emitter.instruction("mov ecx, eax");                            // preserve the low 32-bit payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov DWORD PTR [rax], ecx");                // store one 32-bit word through the checked pointer
        }
        (Arch::X86_64, PointerWidth::Word64) => {
            ctx.emitter.instruction("mov rcx, rax");                            // preserve the machine-word payload while restoring the pointer
            abi::emit_pop_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov QWORD PTR [rax], rcx");                // store one machine word through the checked pointer
        }
    }
}

/// Materializes the EIR void/null sentinel for storing a void write result.
fn emit_void_result(ctx: &mut FunctionContext<'_>) {
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
}

/// Verifies a pointer builtin received the expected number of operands.
fn ensure_arg_count(inst: &Instruction, name: &str, expected: usize) -> Result<()> {
    if inst.operands.len() == expected {
        return Ok(());
    }
    Err(CodegenIrError::invalid_module(format!(
        "{} expected {} args, got {}",
        name,
        expected,
        inst.operands.len()
    )))
}

/// Lowers `zval_pack(value)` by boxing the operand as a Mixed cell and invoking
/// `__rt_zval_pack`, which returns a pointer to a freshly allocated 16-byte zval.
///
/// `__rt_zval_pack` only reads the `(tag, lo, hi)` triple out of the boxed Mixed
/// cell; it never retains or frees that cell. When the operand was not already
/// Mixed/Union, `emit_box_current_value_as_mixed` allocated a fresh owned box
/// (persisting strings, increfing array/object/mixed children), so that box is a
/// throwaway temporary that must be deep-released after the pack call or it leaks
/// one Mixed cell per call. When the operand is already Mixed/Union no box was
/// created, so the operand's own live cell must not be freed here.
pub(crate) fn lower_zval_pack(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "zval_pack", 1)?;
    let value = expect_operand(inst, 0)?;
    let value_ty = ctx.value_php_type(value)?;
    let boxed_a_temporary = !matches!(value_ty, PhpType::Mixed | PhpType::Union(_));
    ctx.load_value_to_result(value)?;
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &value_ty);
    if boxed_a_temporary {
        let box_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, box_reg);
        abi::emit_call_label(ctx.emitter, "__rt_zval_pack");
        abi::emit_push_reg(ctx.emitter, box_reg);                              // stash the returned zval pointer across the box release
        emit_load_temp_box_for_release(ctx);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_free_deep");
        abi::emit_pop_reg(ctx.emitter, box_reg);                               // recover the zval pointer as the builtin result
        emit_drop_temp_box_slot(ctx);
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_zval_pack");
    }
    store_if_result(ctx, inst)
}

/// Loads the throwaway Mixed box pointer so it can be released after `zval_pack`.
fn emit_load_temp_box_for_release(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // reload the throwaway box pointer from the deeper temporary slot
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");           // reload the throwaway box pointer from the deeper temporary slot
        }
    }
}

/// Drops the temporary stack slot that held the throwaway Mixed box pointer.
fn emit_drop_temp_box_slot(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("add sp, sp, #16");                         // discard the freed box slot without clobbering the zval result
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("add rsp, 16");                             // discard the freed box slot without clobbering the zval result
        }
    }
}

/// Lowers `zval_unpack(zval_ptr)` by invoking `__rt_zval_unpack`.
pub(crate) fn lower_zval_unpack(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "zval_unpack", 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_pointer_payload(ctx, pointer, "zval_unpack")?;
    abi::emit_call_label(ctx.emitter, "__rt_zval_unpack");
    store_if_result(ctx, inst)
}

/// Lowers `zval_type(zval_ptr)` by returning the PHP `IS_*` type byte.
pub(crate) fn lower_zval_type(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "zval_type", 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_pointer_payload(ctx, pointer, "zval_type")?;
    abi::emit_call_label(ctx.emitter, "__rt_zval_type");
    store_if_result(ctx, inst)
}

/// Lowers `zval_free(zval_ptr)` by releasing the zval block and owned children.
pub(crate) fn lower_zval_free(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "zval_free", 1)?;
    let pointer = expect_operand(inst, 0)?;
    load_pointer_payload(ctx, pointer, "zval_free")?;
    abi::emit_call_label(ctx.emitter, "__rt_zval_free");
    store_if_result(ctx, inst)
}

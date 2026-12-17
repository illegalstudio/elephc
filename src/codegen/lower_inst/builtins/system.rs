//! Purpose:
//! Lowers date/time system builtins for the EIR backend.
//! Marshals already-evaluated EIR operands into the shared runtime helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Time builtins are effectful and must reuse the target-aware runtime
//!   helpers rather than duplicating libc/syscall behavior in the EIR backend.

use crate::codegen::abi;
use crate::codegen::platform::{Arch, Platform};
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::{expect_operand, load_value_to_first_int_arg, store_if_result};

/// Lowers `date(format, timestamp?)` through the shared formatter runtime helper.
pub(crate) fn lower_date(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_date_like(ctx, inst, "date", "__rt_date")
}

/// Lowers `gmdate(format[, timestamp])`: the UTC counterpart of `date()`.
///
/// Identical argument marshalling to `date()`, but dispatches to `__rt_gmdate`, which formats
/// the instant in UTC regardless of the active default timezone.
pub(crate) fn lower_gmdate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_date_like(ctx, inst, "gmdate", "__rt_gmdate")
}

/// Shared lowering for `date`/`gmdate`: marshals the optional timestamp and format, then calls
/// `runtime_symbol` (`__rt_date` for local time, `__rt_gmdate` for UTC). `name` is used for the
/// argument-count diagnostic only.
fn lower_date_like(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    runtime_symbol: &str,
) -> Result<()> {
    ensure_arg_count_between(inst, name, 1, 2)?;
    let format = expect_operand(inst, 0)?;
    let timestamp = inst.operands.get(1).copied();

    // Materialize the format string first, then stage it across timestamp loading:
    // coercing a boxed Mixed timestamp calls a runtime helper that clobbers the
    // string registers, so the format pointer/length are parked on the stack and
    // restored immediately before the formatter call. Materializing the format
    // first also lets it be a boxed Mixed value (e.g. a foreach loop variable).
    load_date_string_arg(ctx, format, "date format")?;
    stage_date_string_regs(ctx);
    load_date_timestamp(ctx, timestamp)?;
    unstage_date_string_regs(ctx);
    abi::emit_call_label(ctx.emitter, runtime_symbol);
    store_if_result(ctx, inst)
}

/// Lowers `date_default_timezone_get()` through the shared runtime helper.
///
/// Takes no arguments; `__rt_date_default_timezone_get` returns the stored timezone
/// identifier (or the literal `"UTC"` when none was set) in the string-result registers.
pub(crate) fn lower_date_default_timezone_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "date_default_timezone_get", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_date_default_timezone_get");
    store_if_result(ctx, inst)
}

/// Lowers `date_default_timezone_set(timezoneId)` through the shared runtime helper.
///
/// Materializes the identifier string into the registers the helper reads (ptr/len in
/// `x1`/`x2` on ARM64, `rax`/`rdx` on x86_64), then `__rt_date_default_timezone_set`
/// applies it via libc `putenv`+`tzset` and returns PHP `true` in the integer-result register.
pub(crate) fn lower_date_default_timezone_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "date_default_timezone_set", 1)?;
    let identifier = expect_operand(inst, 0)?;
    require_string(
        ctx.value_php_type(identifier)?,
        "date_default_timezone_set timezone",
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.load_string_value_to_regs(identifier, "x1", "x2")?,
        Arch::X86_64 => ctx.load_string_value_to_regs(identifier, "rax", "rdx")?,
    }
    abi::emit_call_label(ctx.emitter, "__rt_date_default_timezone_set");
    store_if_result(ctx, inst)
}

/// Lowers `microtime()` / `microtime(true)` / `microtime(false)` / `microtime($flag)`.
///
/// Dispatch is driven by the arg-aware result type set in `ir_lower` (see
/// `call_return_type_for_args` and the `microtime` fallback in `call_return_type`):
/// `Float` (literal `true`) calls the existing `__rt_microtime` float helper; `Str`
/// (omitted / literal `false`) calls `__rt_microtime_str`, which builds the
/// "0.NNNNNNNN sec" string on the stack and persists it; `Mixed` (non-literal flag)
/// marshals the flag and calls `__rt_microtime_mixed`, which branches at runtime and
/// boxes either the string or the float.
pub(crate) fn lower_microtime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "microtime", 0, 1)?;
    match inst.result_php_type.codegen_repr() {
        PhpType::Float => {
            // microtime(true): existing float helper, result in d0/xmm0.
            abi::emit_call_label(ctx.emitter, "__rt_microtime");
        }
        PhpType::Str => {
            // microtime() / microtime(false): the "0.NNNNNNNN sec" string form.
            abi::emit_call_label(ctx.emitter, "__rt_microtime_str");
        }
        _ => {
            // microtime($flag): the flag is a runtime value, so box string|float as Mixed.
            if let Some(as_float) = inst.operands.first().copied() {
                match ctx.emitter.target.arch {
                    Arch::AArch64 => materialize_integer_arg(ctx, as_float, "x0", "microtime as_float")?,
                    Arch::X86_64 => materialize_integer_arg(ctx, as_float, "rdi", "microtime as_float")?,
                }
            }
            abi::emit_call_label(ctx.emitter, "__rt_microtime_mixed");
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `mktime(hour, minute, second, month, day, year)` through the runtime helper.
pub(crate) fn lower_mktime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_mktime_like(ctx, inst, "mktime", "__rt_mktime")
}

/// Lowers `gmmktime(...)`: the UTC counterpart of `mktime()`.
///
/// Identical six-integer argument marshalling, but dispatches to `__rt_gmmktime`, which
/// interprets the broken-down date/time as UTC (`timegm`) instead of local time.
pub(crate) fn lower_gmmktime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_mktime_like(ctx, inst, "gmmktime", "__rt_gmmktime")
}

/// Lowers `checkdate(month, day, year)` through the shared Gregorian-validation runtime helper.
///
/// Marshals the three integers into the leading ABI argument registers (unboxing any boxed
/// `Mixed`/`Union` argument), then calls `__rt_checkdate`, which returns PHP `true`/`false` in the
/// integer result register for a valid/invalid date.
pub(crate) fn lower_checkdate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "checkdate", 3)?;
    marshal_integer_args(
        ctx,
        inst,
        &["checkdate month", "checkdate day", "checkdate year"],
    )?;
    abi::emit_call_label(ctx.emitter, "__rt_checkdate");
    store_if_result(ctx, inst)
}

/// Lowers `getdate([$timestamp])` through the shared decomposition runtime helper.
///
/// Marshals the optional timestamp (resolved to the current time when omitted; a boxed
/// `Mixed`/`Union` argument is unboxed) into the integer result register where `__rt_getdate`
/// reads it, then boxes the returned associative-array hash pointer into a `Mixed` cell — the same
/// representation `stat`/`getdate` use, so the checker types the result `Mixed`.
pub(crate) fn lower_getdate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "getdate", 0, 1)?;
    load_date_timestamp(ctx, inst.operands.first().copied())?;
    abi::emit_call_label(ctx.emitter, "__rt_getdate");
    emit_box_hash_pointer_as_assoc_mixed(ctx);
    store_if_result(ctx, inst)
}

/// Boxes the raw associative-array hash pointer in the integer result register into a `Mixed` cell
/// (runtime tag 5), the representation `getdate`/`localtime` results use — mirroring `stat`.
///
/// `__rt_mixed_from_value` increfs a tag-5 payload so the box can share a hash the
/// caller still holds. These helpers return a freshly allocated hash and then drop
/// the raw pointer, so the caller's ref has to be released after boxing or the
/// hash, its keys, and its values stay live after the Mixed cell is freed.
///
/// Shared rather than copied: `ob_get_status` had its own version of this without the
/// release, and leaked nine blocks per call as a result (issue #938). Every builtin that
/// returns a freshly built hash by raw pointer belongs on this one.
pub(super) fn emit_box_hash_pointer_as_assoc_mixed(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    emit_scratch_reserve(ctx, 16);
    emit_store_result_to_scratch(ctx, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // Mixed payload low word = hash pointer
            ctx.emitter.instruction("mov x2, #0");                              // associative-array payloads do not use the high word
            ctx.emitter.instruction("mov x0, #5");                              // runtime tag 5 = associative array
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // Mixed payload low word = hash pointer
            ctx.emitter.instruction("xor esi, esi");                            // associative-array payloads do not use the high word
            ctx.emitter.instruction("mov rax, 5");                              // runtime tag 5 = associative array
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
    }
    emit_store_result_to_scratch(ctx, 8);
    emit_load_scratch_to_reg(ctx, result, 0);
    abi::emit_decref_if_refcounted(
        ctx.emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Str),
        },
    );
    emit_load_scratch_to_reg(ctx, result, 8);
    emit_scratch_release(ctx, 16);
}

/// Lowers `localtime([$timestamp[, $associative]])` through the shared decomposition runtime helper.
///
/// `__rt_localtime` reads the timestamp from the integer result register (`x0`/`rax`) and the
/// associative-keys flag from the second argument register (`x1`/`rsi`) — an irregular ABI, so the
/// two values are staged in scratch (the flag may unbox a `Mixed`, clobbering the timestamp) and
/// reloaded into their distinct registers with no intervening call, then the returned hash pointer
/// is boxed into a `Mixed` associative-array cell like `getdate`.
pub(crate) fn lower_localtime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "localtime", 0, 2)?;
    emit_scratch_reserve(ctx, 16);
    load_date_timestamp(ctx, inst.operands.first().copied())?;
    emit_store_result_to_scratch(ctx, 0);
    match inst.operands.get(1).copied() {
        Some(flag) => resolve_integer_arg_to_result(ctx, flag, "localtime associative flag")?,
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0),
    }
    emit_store_result_to_scratch(ctx, 8);
    emit_load_scratch_to_reg(ctx, abi::int_result_reg(ctx.emitter), 0);
    emit_load_scratch_to_reg(ctx, abi::int_arg_reg_name(ctx.emitter.target, 1), 8);
    emit_scratch_release(ctx, 16);
    abi::emit_call_label(ctx.emitter, "__rt_localtime");
    emit_box_hash_pointer_as_assoc_mixed(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `hrtime([$as_number])` through the monotonic-clock runtime helper.
///
/// `__rt_hrtime` reads the as-number flag from the integer result register (`x0`/`rax`) and returns
/// an already-boxed `Mixed` result — a boxed `[sec, nsec]` array when the flag is `0`/false, or a
/// boxed nanosecond integer when truthy — so no post-call boxing is needed. Unlike the timestamp
/// builtins the omitted-argument default is `0` (array form), not the current time.
pub(crate) fn lower_hrtime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "hrtime", 0, 1)?;
    match inst.operands.first().copied() {
        Some(flag) => resolve_integer_arg_to_result(ctx, flag, "hrtime as_number flag")?,
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0),
    }
    abi::emit_call_label(ctx.emitter, "__rt_hrtime");
    store_if_result(ctx, inst)
}

/// Lowers `http_response_code([$code])` to `__rt_http_response_code`. The code (or
/// 0 = "read current" when omitted) goes into the first integer argument register;
/// the routine returns the resulting status as an int. PHP semantics (read vs set,
/// return-previous) live in the bridge's `elephc_web_set_status`.
pub(crate) fn lower_http_response_code(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "http_response_code", 0, 1)?;
    match inst.operands.first().copied() {
        Some(code) => {
            load_value_to_first_int_arg(ctx, code)?;
        }
        None => abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            0,
        ),
    }
    abi::emit_call_label(ctx.emitter, "__rt_http_response_code");
    box_status_or_bool_result(ctx);
    store_if_result(ctx, inst)
}

/// Boxes the `__rt_http_response_code` answer as PHP `int|bool` Mixed: -1 is `false`
/// (refused set, or a CLI read with no status), -2 is `true` (a CLI set), any other
/// value is the integer status.
fn box_status_or_bool_result(ctx: &mut FunctionContext<'_>) {
    let false_label = ctx.next_label("http_code_false");
    let true_label = ctx.next_label("http_code_true");
    let bool_label = ctx.next_label("http_code_bool");
    let done_label = ctx.next_label("http_code_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // compare the raw answer against the false sentinel
            ctx.emitter.instruction(&format!("b.eq {}", false_label));          // box PHP false
            ctx.emitter.instruction("cmn x0, #2");                              // compare the raw answer against the true sentinel
            ctx.emitter.instruction(&format!("b.eq {}", true_label));           // box PHP true
            ctx.emitter.instruction("mov x1, x0");                              // pass the status as the Mixed integer payload
            ctx.emitter.instruction("mov x2, #0");                              // integer Mixed payloads do not use a high word
            ctx.emitter.instruction("mov x0, #0");                              // select runtime tag 0 for an integer Mixed value
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the boolean boxing
            ctx.emitter.label(&false_label);
            ctx.emitter.instruction("mov x1, #0");                              // false payload
            ctx.emitter.instruction(&format!("b {}", bool_label));              // share the boolean boxing
            ctx.emitter.label(&true_label);
            ctx.emitter.instruction("mov x1, #1");                              // true payload
            ctx.emitter.label(&bool_label);
            ctx.emitter.instruction("mov x2, #0");                              // clear the unused high payload word
            ctx.emitter.instruction("mov x0, #3");                              // select runtime tag 3 for a boolean Mixed value
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // compare the raw answer against the false sentinel
            ctx.emitter.instruction(&format!("je {}", false_label));            // box PHP false
            ctx.emitter.instruction("cmp rax, -2");                             // compare the raw answer against the true sentinel
            ctx.emitter.instruction(&format!("je {}", true_label));             // box PHP true
            ctx.emitter.instruction("mov rdi, rax");                            // pass the status as the Mixed integer payload
            ctx.emitter.instruction("xor esi, esi");                            // integer Mixed payloads do not use a high word
            ctx.emitter.instruction("xor eax, eax");                            // select runtime tag 0 for an integer Mixed value
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the boolean boxing
            ctx.emitter.label(&false_label);
            ctx.emitter.instruction("xor edi, edi");                            // false payload
            ctx.emitter.instruction(&format!("jmp {}", bool_label));            // share the boolean boxing
            ctx.emitter.label(&true_label);
            ctx.emitter.instruction("mov edi, 1");                              // true payload
            ctx.emitter.label(&bool_label);
            ctx.emitter.instruction("xor esi, esi");                            // clear the unused high payload word
            ctx.emitter.instruction("mov eax, 3");                              // select runtime tag 3 for a boolean Mixed value
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
    }
}

/// Lowers `header($line[, $replace[, $code]])` to `__rt_header`, materializing the
/// four C-ABI integer arguments: arg0=line ptr, arg1=line len, arg2=`$replace`
/// (default true), arg3=`$response_code` (default 0). `$replace`/`$code` are staged
/// to scratch first (their evaluation may call helpers that clobber the string
/// registers), then the line string is loaded and the staged ints reloaded into
/// arg2/arg3. All PHP `header()` behavior lives in the bridge (`elephc_web_header`).
pub(crate) fn lower_header(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "header", 1, 3)?;
    let line = expect_operand(inst, 0)?;
    emit_scratch_reserve(ctx, 16);
    // $replace (default true = 1) → scratch[0]
    match inst.operands.get(1).copied() {
        Some(value) => resolve_integer_arg_to_result(ctx, value, "header replace flag")?,
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1),
    }
    emit_store_result_to_scratch(ctx, 0);
    // $response_code (default 0) → scratch[8]
    match inst.operands.get(2).copied() {
        Some(value) => resolve_integer_arg_to_result(ctx, value, "header response_code")?,
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0),
    }
    emit_store_result_to_scratch(ctx, 8);
    // line string → string-result regs, then move ptr/len into arg0/arg1
    super::io::load_string_to_result(ctx, line, "header line")?;
    emit_move_string_result_to_first_two_args(ctx);
    // staged ints → arg2 ($replace) / arg3 ($response_code)
    emit_load_scratch_to_arg_reg(ctx, 2, 0);
    emit_load_scratch_to_arg_reg(ctx, 3, 8);
    emit_scratch_release(ctx, 16);
    abi::emit_call_label(ctx.emitter, "__rt_header");
    store_if_result(ctx, inst)
}

/// Moves the string-result registers (AArch64 `x1`=ptr/`x2`=len, x86_64 `rax`=ptr/
/// `rdx`=len) into the first two C-ABI integer argument registers (ptr→arg0, len→arg1).
fn emit_move_string_result_to_first_two_args(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // line pointer → first argument register
            ctx.emitter.instruction("mov x1, x2");                              // line length → second argument register
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // line pointer → first argument register
            ctx.emitter.instruction("mov rsi, rdx");                            // line length → second argument register
        }
    }
}

/// Shared lowering for `mktime`/`gmmktime`: marshals the six date/time integers into the ABI
/// argument registers, then calls `runtime_symbol` (`__rt_mktime` for local time, `__rt_gmmktime`
/// for UTC). `name` is used for the argument-count diagnostic only.
fn lower_mktime_like(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    runtime_symbol: &str,
) -> Result<()> {
    super::ensure_arg_count(inst, name, 6)?;
    marshal_integer_args(ctx, inst, &MKTIME_ARG_LABELS)?;
    abi::emit_call_label(ctx.emitter, runtime_symbol);
    store_if_result(ctx, inst)
}

/// Diagnostic labels for the six `mktime`/`gmmktime` integer arguments, in ABI order.
const MKTIME_ARG_LABELS: [&str; 6] = [
    "mktime hour",
    "mktime minute",
    "mktime second",
    "mktime month",
    "mktime day",
    "mktime year",
];

/// Marshals `labels.len()` integer arguments into the leading ABI argument registers, unboxing any
/// `Mixed`/`Union` argument first.
///
/// Date/time runtimes such as `mktime`/`gmmktime`/`checkdate` pass their integers in argument
/// registers (`x0`-`x5`, or `rdi`/`rsi`/`rdx`/`rcx`/`r8`/`r9`). Unboxing a `Mixed` argument calls
/// `__rt_mixed_cast_int`, which clobbers the caller-saved argument registers, so loading the
/// integers straight into those registers would lose every argument resolved before a later boxed
/// one (the bug `test_mktime_unboxes_mixed_args` covers). Each argument is instead resolved to a
/// plain integer one at a time and staged in a 16-byte-aligned stack scratch area below the frame —
/// untouched by the unbox calls, whose own frames sit below it — then all are reloaded into the
/// argument registers with no intervening call.
fn marshal_integer_args(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    labels: &[&str],
) -> Result<()> {
    let count = labels.len();
    let scratch_bytes = (count * 8).div_ceil(16) * 16; // round the per-arg slots up to 16-byte alignment
    emit_scratch_reserve(ctx, scratch_bytes);
    for (index, label) in labels.iter().enumerate() {
        resolve_integer_arg_to_result(ctx, expect_operand(inst, index)?, label)?;
        emit_store_result_to_scratch(ctx, index * 8);
    }
    for index in 0..count {
        emit_load_scratch_to_arg_reg(ctx, index, index * 8);
    }
    emit_scratch_release(ctx, scratch_bytes);
    Ok(())
}

/// Resolves one date/time integer argument into the canonical integer result register, unboxing a
/// boxed `Mixed`/`Union` value through `__rt_mixed_cast_int`. Genuinely non-integer types (string,
/// float, array) still produce an `unsupported` diagnostic.
fn resolve_integer_arg_to_result(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    context: &str,
) -> Result<()> {
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
        }
        // A numeric string converts by php's weak-mode rules: `mktime(0, 0, 0, 12, 28, $year)`
        // over a year `explode()`d out of "2024-W05" (symfony/validator `WeekValidator`).
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_int");
        }
        ty => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                context, ty
            )));
        }
    }
    Ok(())
}

/// Reserves `bytes` of 16-byte-aligned scratch space below the stack pointer for argument staging.
/// Calls made while resolving arguments push their own frames below this area, so the staged
/// integers are never overwritten.
fn emit_scratch_reserve(ctx: &mut FunctionContext<'_>, bytes: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("sub sp, sp, #{}", bytes));        // reserve 16-byte-aligned argument scratch below the frame
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("sub rsp, {}", bytes));            // reserve 16-byte-aligned argument scratch below the frame
        }
    }
}

/// Releases the scratch space reserved by `emit_scratch_reserve`, restoring the stack pointer.
fn emit_scratch_release(ctx: &mut FunctionContext<'_>, bytes: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("add sp, sp, #{}", bytes));        // release the argument scratch area
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("add rsp, {}", bytes));            // release the argument scratch area
        }
    }
}

/// Stages the canonical integer result register into the scratch slot at `offset` from the stack
/// pointer.
fn emit_store_result_to_scratch(ctx: &mut FunctionContext<'_>, offset: usize) {
    let result = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // stage the resolved integer in scratch
                &format!("str {}, [sp, #{}]", result, offset)
            );
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp + {}], {}", offset, result)); // stage the resolved integer in scratch
        }
    }
}

/// Loads the staged integer at scratch `offset` into the `index`-th integer argument register.
fn emit_load_scratch_to_arg_reg(ctx: &mut FunctionContext<'_>, index: usize, offset: usize) {
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, index);
    emit_load_scratch_to_reg(ctx, arg_reg, offset);
}

/// Loads the staged integer at scratch `offset` into a caller-selected register.
fn emit_load_scratch_to_reg(ctx: &mut FunctionContext<'_>, reg: &str, offset: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {}, [sp, #{}]", reg, offset)); // load the staged integer into the target register
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov {}, QWORD PTR [rsp + {}]", reg, offset)); // load the staged integer into the target register
        }
    }
}

/// Lowers `sleep(seconds)` through the target's C library symbol.
pub(crate) fn lower_sleep(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_unary_blocking_c_call(ctx, inst, "sleep", "sleep seconds")
}

/// Lowers `strtotime(datetime[, baseTimestamp])` through the shared parser runtime helper.
///
/// Returns PHP's `int|false`: a parse failure (the `__rt_strtotime` success flag is clear) is boxed
/// as `Mixed` `false`, and every parsed timestamp (including a real `-1` and a real `i64::MIN`) is
/// boxed as a `Mixed` integer, so `=== false`, `=== -1`, and `echo` all observe distinct results.
/// Supports PHP's optional `$baseTimestamp`. (The `__elephc_strtotime_raw` alias keeps the plain
/// `-1` integer shape for the synthetic `DateTime` internals.)
pub(crate) fn lower_strtotime(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    emit_strtotime_marshal(ctx, inst, "strtotime")?;
    emit_box_strtotime_int_or_false(ctx);
    store_if_result(ctx, inst)
}

/// Boxes the `__rt_strtotime` integer result into a `Mixed` `int|false` cell: a cleared success
/// flag (`x1`/`rdx`) becomes boxed `false` (runtime tag 3), and a parsed timestamp becomes a boxed
/// integer (runtime tag 0). Deciding on the flag rather than on the value keeps every timestamp an
/// integer, a genuine `-1` and a genuine `i64::MIN` (`@-9223372036854775808`) included.
fn emit_box_strtotime_int_or_false(ctx: &mut FunctionContext<'_>) {
    let false_label = ctx.next_label("strtotime_box_false");
    let done_label = ctx.next_label("strtotime_box_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x1, {}", false_label));       // success flag clear → box PHP false instead of an integer
            ctx.emitter.instruction("mov x1, x0");                              // Mixed payload low word = the parsed timestamp
            ctx.emitter.instruction("mov x2, #0");                              // integer payloads do not use the high word
            ctx.emitter.instruction("mov x0, #0");                              // runtime tag 0 = int
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the false-boxing path after boxing the integer
            ctx.emitter.label(&false_label);
            ctx.emitter.instruction("mov x1, #0");                              // boolean payload for false is zero
            ctx.emitter.instruction("mov x2, #0");                              // boolean payloads do not use the high word
            ctx.emitter.instruction("mov x0, #3");                              // runtime tag 3 = bool
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rdx, rdx");                           // did the parse succeed?
            ctx.emitter.instruction(&format!("jz {}", false_label));            // success flag clear → box PHP false instead of an integer
            ctx.emitter.instruction("mov rdi, rax");                            // Mixed payload low word = the parsed timestamp
            ctx.emitter.instruction("xor esi, esi");                            // integer payloads do not use the high word
            ctx.emitter.instruction("mov rax, 0");                              // runtime tag 0 = int
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the false-boxing path after boxing the integer
            ctx.emitter.label(&false_label);
            ctx.emitter.instruction("xor edi, edi");                            // boolean payload for false is zero
            ctx.emitter.instruction("xor esi, esi");                            // boolean payloads do not use the high word
            ctx.emitter.instruction("mov rax, 3");                              // runtime tag 3 = bool
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
    }
}

/// Lowers the internal `__elephc_strtotime_raw(datetime[, baseTimestamp])` alias.
///
/// Backs the synthetic `DateTime` constructor and `modify()`. Marshals the same runtime ABI
/// as `strtotime`, but maps a parse failure to `-1` so callers store the timestamp directly as
/// the legacy `-1` in-object failure value.
pub(crate) fn lower_elephc_strtotime_raw(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    emit_strtotime_marshal(ctx, inst, "__elephc_strtotime_raw")?;
    emit_strtotime_failure_to_minus_one(ctx);
    store_if_result(ctx, inst)
}

/// Reads an integer field of the last-diagnostic record (`__rt_last_error_int`).
pub(crate) fn lower_elephc_last_error_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_last_error_int", 1)?;
    load_last_error_field(ctx, inst, "__elephc_last_error_int field")?;
    abi::emit_call_label(ctx.emitter, "__rt_last_error_int");
    store_if_result(ctx, inst)
}

/// Installs php's `display_errors` mode and answers the previous one (`__rt_set_display_errors`).
pub(crate) fn lower_elephc_display_errors_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_display_errors_set", 1)?;
    load_last_error_field(ctx, inst, "__elephc_display_errors_set mode")?;
    abi::emit_call_label(ctx.emitter, "__rt_set_display_errors");
    store_if_result(ctx, inst)
}

/// Reads a string field of the last-diagnostic record as an owned copy (`__rt_last_error_str`).
pub(crate) fn lower_elephc_last_error_str(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_last_error_str", 1)?;
    load_last_error_field(ctx, inst, "__elephc_last_error_str field")?;
    abi::emit_call_label(ctx.emitter, "__rt_last_error_str");
    store_if_result(ctx, inst)
}

/// Places the record field selector in the first integer argument register.
fn load_last_error_field(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    context: &str,
) -> Result<()> {
    let field = expect_operand(inst, 0)?;
    resolve_integer_arg_to_result(ctx, field, context)?;
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        abi::int_result_reg(ctx.emitter),
    );
    Ok(())
}

/// Tests whether a dynamically named AOT class exposes an inherited or declared constructor.
pub(crate) fn lower_elephc_class_has_constructor(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_class_has_constructor", 1)?;
    super::super::objects::lower_dynamic_class_has_constructor(ctx, inst)
}

/// Classifies a dynamically named class for PDO's custom statement construction rules.
pub(crate) fn lower_elephc_pdo_statement_class_status(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_pdo_statement_class_status", 1)?;
    super::super::objects::lower_dynamic_pdo_statement_class_status(ctx, inst)
}

/// Classifies the late-static called class for `PDO::connect()` driver validation.
pub(crate) fn lower_elephc_pdo_called_class_status(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_pdo_called_class_status", 1)?;
    super::super::objects::lower_dynamic_pdo_called_class_status(ctx, inst)
}

/// Invokes a selected PDOStatement subclass constructor after its native state is initialized.
pub(crate) fn lower_elephc_invoke_pdo_statement_constructor(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_invoke_pdo_statement_constructor", 3)?;
    super::super::objects::lower_dynamic_pdo_statement_constructor_call(ctx, inst)
}

/// Initializes the private PDOStatement base fields on a dynamically allocated subclass.
pub(crate) fn lower_elephc_initialize_pdo_statement(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_initialize_pdo_statement", 5)?;
    super::super::objects::lower_dynamic_pdo_statement_initialize(ctx, inst)
}

/// Marshals the shared `__rt_strtotime` ABI for `strtotime` / `__elephc_strtotime_raw`.
///
/// Loads the datetime string (`x1`/`x2` on ARM64, `rdi`/`rsi` on x86_64), the optional base
/// timestamp (`x0`/`rdx`), and the has-base flag (`x3`/`rcx`: `1` when a base was supplied, `0`
/// so the runtime uses the current time otherwise), then calls `__rt_strtotime`. The datetime
/// string is materialized first: a boxed-`Mixed` argument (e.g. a `foreach` loop variable over a
/// string array) is coerced through a runtime helper that clobbers the integer-argument/result
/// registers, so it must precede the integer-only base (a simple load that cannot clobber the
/// string registers). `name` drives the argument-count and type diagnostics only.
fn emit_strtotime_marshal(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    ensure_arg_count_between(inst, name, 1, 2)?;
    let datetime = expect_operand(inst, 0)?;
    let base = inst.operands.get(1).copied();
    load_date_string_arg(ctx, datetime, name)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if let Some(base) = base {
                materialize_integer_arg(ctx, base, "x0", "strtotime base")?;
                ctx.emitter.instruction("mov x3, #1");                          // a base timestamp was provided
            } else {
                ctx.emitter.instruction("mov x3, #0");                          // no base → runtime uses the current time
            }
        }
        Arch::X86_64 => {
            if let Some(base) = base {
                materialize_integer_arg(ctx, base, "rdx", "strtotime base")?;
                ctx.emitter.instruction("mov rcx, 1");                          // a base timestamp was provided
            } else {
                ctx.emitter.instruction("xor ecx, ecx");                        // no base → runtime uses the current time
            }
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_strtotime");
    Ok(())
}

/// Maps a failed `__rt_strtotime` parse (success flag clear) to `-1` in the integer result.
///
/// Keeps `-1` itself usable as a real pre-epoch timestamp: only a failure is rewritten, so the
/// synthetic `DateTime` callers that store the raw integer observe PHP's `false`-on-failure
/// contract as the legacy `-1` in-object value, and a parsed `i64::MIN` stays a timestamp.
fn emit_strtotime_failure_to_minus_one(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x13, #-1");                            // legacy in-object failure value
            ctx.emitter.instruction("cmp x1, #0");                              // did the parse fail (success flag clear)?
            ctx.emitter.instruction("csel x0, x13, x0, eq");                    // failure → -1, otherwise keep the timestamp
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, -1");                             // legacy in-object failure value
            ctx.emitter.instruction("test rdx, rdx");                           // did the parse fail (success flag clear)?
            ctx.emitter.instruction("cmovz rax, r10");                          // failure → -1, otherwise keep the timestamp
        }
    }
}

/// Lowers `time()` through the shared wall-clock runtime helper.
pub(crate) fn lower_time(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "time", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_time");
    store_if_result(ctx, inst)
}

/// The warning php-src raises from `dl()` when `enable_dl` is off.
const DL_DISABLED_WARNING: &str = "Warning: dl(): Dynamically loaded extensions aren't enabled\n";

/// Lowers `dl($extension_filename)`: a compiled program has no extension to load, so it
/// answers as php-src does with `enable_dl` off, a warning and `false`. The argument is
/// already evaluated; its value is not consulted.
pub(crate) fn lower_dl(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "dl", 1)?;
    let (label, len) = ctx.data.add_string(DL_DISABLED_WARNING.as_bytes());
    let (pointer, length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, pointer, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    store_if_result(ctx, inst)
}

/// Lowers `error_get_last()` onto `__rt_error_get_last`, which returns a fresh `Mixed` cell.
pub(crate) fn lower_error_get_last(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "error_get_last", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_error_get_last");
    store_if_result(ctx, inst)
}

/// Lowers `error_clear_last()` onto `__rt_error_clear_last`, which frees the recorded error.
pub(crate) fn lower_error_clear_last(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "error_clear_last", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_error_clear_last");
    store_if_result(ctx, inst)
}

/// Lowers `getmypid()` through the target's C library `getpid()`.
///
/// `getpid()` returns a 32-bit `pid_t`, and neither ABI defines the upper half of the 64-bit
/// result register for an `int` return, so the id is sign-extended before it is stored as a
/// PHP integer. The call is made on every evaluation rather than cached, so a `pcntl_fork()`
/// child reports its own id.
pub(crate) fn lower_getmypid(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "getmypid", 0)?;
    ctx.emitter.bl_c("getpid");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sxtw x0, w0");                             // widen the 32-bit pid_t into a 64-bit PHP integer
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("movsxd rax, eax");                         // widen the 32-bit pid_t into a 64-bit PHP integer
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `usleep(microseconds)` through the target's C library symbol.
pub(crate) fn lower_usleep(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_unary_blocking_c_call(ctx, inst, "usleep", "usleep microseconds")
}

/// Lowers one weak-mode float `exit()` status.
///
/// Finite values inside the signed integer range follow PHP's float-to-int coercion, which
/// emits the precision deprecation through `__rt_float_key_to_int`. Out-of-range values,
/// infinities and NaN are printed as their PHP string spelling instead; NaN keeps PHP's
/// coercion warning.
fn lower_weak_float_exit(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let nan = ctx.next_label("exit_float_nan");
    let print = ctx.next_label("exit_float_print");
    let dynamic = ctx.next_label("exit_float_dynamic");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d0, d0");                             // classify NaN before the ordered range checks
            ctx.emitter.instruction(&format!("b.vs {nan}"));                    // NaN prints its NAN spelling
            abi::emit_load_int_immediate(ctx.emitter, "x9", 0x43e0000000000000);
            ctx.emitter.instruction("fmov d1, x9");                             // load positive 2^63, outside the signed int range
            ctx.emitter.instruction("fcmp d0, d1");                             // compare the positive bound inclusively
            ctx.emitter.instruction(&format!("b.ge {print}"));                  // large finite values print as strings
            abi::emit_load_int_immediate(ctx.emitter, "x9", 0xc3e0000000000000_u64 as i64);
            ctx.emitter.instruction("fmov d1, x9");                             // load negative 2^63, the minimum signed int
            ctx.emitter.instruction("fcmp d0, d1");                             // compare the negative bound exclusively
            ctx.emitter.instruction(&format!("b.lt {print}"));                  // below-range values print as strings
            abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");         // convert in-range floats with PHP's precision deprecation
            ctx.emitter.instruction(&format!("b {dynamic}"));                   // terminate with the converted integer status
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm0, xmm0");                      // classify NaN before the ordered range checks
            ctx.emitter.instruction(&format!("jp {nan}"));                      // NaN prints its NAN spelling
            abi::emit_load_int_immediate(ctx.emitter, "r10", 0x43e0000000000000);
            ctx.emitter.instruction("movq xmm1, r10");                          // load positive 2^63, outside the signed int range
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare the positive bound inclusively
            ctx.emitter.instruction(&format!("jae {print}"));                   // large finite values print as strings
            abi::emit_load_int_immediate(ctx.emitter, "r10", 0xc3e0000000000000_u64 as i64);
            ctx.emitter.instruction("movq xmm1, r10");                          // load negative 2^63, the minimum signed int
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare the negative bound exclusively
            ctx.emitter.instruction(&format!("jb {print}"));                    // below-range values print as strings
            abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");         // convert in-range floats with PHP's precision deprecation
            ctx.emitter.instruction(&format!("jmp {dynamic}"));                 // terminate with the converted integer status
        }
    }
    ctx.emitter.label(&nan);
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx,
        "Warning: unexpected NAN value was coerced to string\n",
        true,
    );
    // The diagnostic clobbers the float result registers, and NaN always prints the same
    // three bytes, so write the literal instead of re-formatting the lost value.
    let (nan_label, nan_len) = ctx.data.add_string(b"NAN");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &nan_label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, nan_len as i64);
    abi::emit_write_stdout(ctx.emitter, &PhpType::Str);                         // write NAN without a newline
    emit_exit_zero(ctx);                                                        // PHP's string exit always succeeds
    ctx.emitter.label(&print);
    abi::emit_call_label(ctx.emitter, "__rt_ftoa_repr");                    // format finite out-of-range values and infinities
    abi::emit_write_stdout(ctx.emitter, &PhpType::Str);                         // write the formatted status without a newline
    emit_exit_zero(ctx);                                                        // PHP's string exit always succeeds
    ctx.emitter.label(&dynamic);
    emit_dynamic_exit(ctx);
    Ok(())
}

/// Lowers one `exit()`/`die()` status that arrives as a nullable integer.
///
/// The tagged scalar carries the integer payload in the result register and the runtime tag in
/// the adjacent one. PHP's weak mode treats a null status as the null deprecation followed by a
/// zero exit code, and any integer status as the exit code itself. A strict call site instead
/// raises the null `TypeError` its `string|int` signature requires.
fn lower_tagged_scalar_exit(ctx: &mut FunctionContext<'_>, strict_php: bool) -> Result<()> {
    let null = ctx.next_label("exit_tagged_null");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x1, #{}", crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            ctx.emitter.instruction(&format!("b.eq {null}"));                   // null takes the null-status path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rdx, {}", crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            ctx.emitter.instruction(&format!("je {null}"));                     // null takes the null-status path
        }
    }
    emit_dynamic_exit(ctx);
    ctx.emitter.label(&null);
    if strict_php {
        emit_exit_strict_status_error(ctx, "null");
    } else {
        emit_null_exit_deprecation(ctx);
        emit_exit_zero(ctx);
    }
    Ok(())
}

/// Lowers one `exit()`/`die()` status that arrives as a boxed `Mixed`.
///
/// PHP's `string|int` parameter coercion is applied to the runtime tag: integers and booleans
/// select the exit code, strings print and succeed, floats follow the weak float path, and null
/// keeps its deprecation. A strict call site raises the tag's `TypeError` instead. Arrays,
/// resources, and objects raise PHP's catchable `TypeError` in both modes.
fn lower_mixed_exit(ctx: &mut FunctionContext<'_>, status: ValueId, strict_php: bool) -> Result<()> {
    let int_case = ctx.next_label("exit_mixed_int");
    let string_case = ctx.next_label("exit_mixed_string");
    let float_case = ctx.next_label("exit_mixed_float");
    let bool_case = ctx.next_label("exit_mixed_bool");
    let null_case = ctx.next_label("exit_mixed_null");
    let array_case = ctx.next_label("exit_mixed_array");
    let resource_case = ctx.next_label("exit_mixed_resource");
    let object_case = ctx.next_label("exit_mixed_object");
    let other_case = ctx.next_label("exit_mixed_other");

    abi::emit_call_label(ctx.emitter, "__rt_mixed_deref_reference");            // a reference cell hands over the value it aliases
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");                      // tag in the result register, payload in the argument registers
    for (tag, label) in [
        (0u8, &int_case),
        (1, &string_case),
        (2, &float_case),
        (3, &bool_case),
        (4, &array_case),
        (5, &array_case),
        (6, &object_case),
        (8, &null_case),
        (9, &resource_case),
    ] {
        super::scalar_metadata::emit_branch_on_gettype_mixed_tag(ctx, tag, label);
    }
    abi::emit_jump(ctx.emitter, &other_case);

    ctx.emitter.label(&int_case);
    move_unboxed_payload_to_result(ctx);
    emit_dynamic_exit(ctx);
    ctx.emitter.label(&bool_case);
    if strict_php {
        // PHP names a boolean status by its value, not by the `bool` type.
        let truthy = ctx.next_label("exit_mixed_strict_true");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz x1, {truthy}"));         // a non-zero bool payload is `true`
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rdi, rdi");                       // classify the boxed bool payload
                ctx.emitter.instruction(&format!("jne {truthy}"));              // a non-zero bool payload is `true`
            }
        }
        emit_exit_strict_status_error(ctx, "false");
        ctx.emitter.label(&truthy);
        emit_exit_strict_status_error(ctx, "true");
    } else {
        move_unboxed_payload_to_result(ctx);
        emit_dynamic_exit(ctx);
    }
    ctx.emitter.label(&null_case);
    if strict_php {
        emit_exit_strict_status_error(ctx, "null");
    } else {
        emit_null_exit_deprecation(ctx);
        emit_exit_zero(ctx);
    }
    ctx.emitter.label(&string_case);
    move_unboxed_string_to_result(ctx);
    abi::emit_write_stdout(ctx.emitter, &PhpType::Str);
    emit_exit_zero(ctx);
    ctx.emitter.label(&float_case);
    if strict_php {
        emit_exit_strict_status_error(ctx, "float");
    } else {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("fmov d0, x1");                         // move the unboxed float bits into the FP result register
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("movq xmm0, rdi");                      // move the unboxed float bits into the FP result register
            }
        }
        lower_weak_float_exit(ctx)?;
    }
    ctx.emitter.label(&array_case);
    super::super::exceptions::emit_type_error(
        ctx,
        "exit(): Argument #1 ($status) must be of type string|int, array given",
    );
    ctx.emitter.label(&resource_case);
    super::super::exceptions::emit_type_error(
        ctx,
        "exit(): Argument #1 ($status) must be of type string|int, resource given",
    );
    ctx.emitter.label(&object_case);
    if strict_php {
        move_unboxed_payload_to_result(ctx);
        crate::codegen::lower_inst::runtime_class_messages::emit_runtime_class_name_to_string_result(
            ctx,
            abi::int_result_reg(ctx.emitter),
            "object",
        );
        crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_prefix(
            ctx,
            "exit(): Argument #1 ($status) must be of type string|int, ",
        );
        crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_suffix(ctx, " given");
        super::super::exceptions::emit_type_error_from_string_result(ctx);
    } else {
        // Weak mode coerces a stringable object through `__toString()`; a class without one
        // keeps PHP's `string|int` TypeError. The object pointer is still in the unboxed
        // payload register at this label.
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                crate::codegen::lower_inst::conversions::emit_object_tostring_or_exit_error(
                    ctx, status, "x1",
                )?;
            }
            Arch::X86_64 => {
                crate::codegen::lower_inst::conversions::emit_object_tostring_or_exit_error(
                    ctx, status, "rdi",
                )?;
            }
        }
        emit_exit_zero(ctx);
    }
    ctx.emitter.label(&other_case);
    super::super::exceptions::emit_type_error(
        ctx,
        "exit(): Argument #1 ($status) must be of type string|int, object given",
    );
    Ok(())
}

/// Moves the unboxed `Mixed` payload word into the integer result register.
fn move_unboxed_payload_to_result(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("mov x0, x1"),                 // payload low word becomes the exit status
        Arch::X86_64 => ctx.emitter.instruction("mov rax, rdi"),                // payload low word becomes the exit status
    }
}

/// Moves the unboxed `Mixed` string payload into the string result registers.
fn move_unboxed_string_to_result(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // x1/x2 already hold the unboxed string pointer and length.
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // pointer moves from the payload register into the string result
        }
    }
}

/// Emits PHP 8's null-to-`string|int` deprecation for an `exit()`/`die()` status.
fn emit_null_exit_deprecation(ctx: &mut FunctionContext<'_>) {
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx,
        "Deprecated: exit(): Passing null to parameter #1 ($status) of type string|int is deprecated\n",
        true,
    );
}

/// Raises PHP's catchable `TypeError` for a strict call site's non-`string|int` status.
fn emit_exit_strict_status_error(ctx: &mut FunctionContext<'_>, actual: &str) {
    super::super::exceptions::emit_type_error(
        ctx,
        &format!(
            "exit(): Argument #1 ($status) must be of type string|int, {actual} given"
        ),
    );
}

/// Lowers `exit(status?)` and `die(status?)` by terminating the current process.
///
/// The FIRST thing emitted is the `register_shutdown_function()` drain, and its position is the
/// whole point of the surface: php runs those callbacks on `exit()` and does NOT run `finally`
/// blocks there, so a `try`/`finally` drain — which is what `--web` had, and all a CLI copy of
/// it would have given — misses exactly the path a console application takes
/// (`Application::run()` ends in `exit($code)`). Measured on php 8.5.10 and on elephc alike:
/// `try { exit(3); } finally { echo "FINALLY"; }` prints no `FINALLY` in either.
///
/// It goes ahead of the status load rather than after it because the callbacks are PHP and may
/// write output, and that output must be produced before the `__rt_ob_flush_all` below. The
/// status operand survives the call: it is loaded from its frame home afterwards, the same way
/// it already survives whatever `exit(f())` called to compute it. The `--web` arm gets the same
/// call for the same reason — `exit()` in a request handler returns through the handler
/// epilogue and never reaches the request wrapper's `finally` either.
///
/// `emit_php_shutdown_drain` emits nothing when the program has no shutdown registry, so a
/// program that never names `register_shutdown_function` keeps its previous exit sequence byte
/// for byte.
pub(super) fn lower_exit(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "exit", 0, 1)?;
    crate::codegen::frame::emit_php_shutdown_drain(ctx);
    if ctx.web {
        // A web worker invokes the compiled top level once per HTTP request. PHP `exit` ends
        // that request, not the prefork worker: flush captured output and return to
        // `elephc_web_run` so it can construct the response and serve the next request.
        if let Some(status) = inst.operands.first().copied() {
            emit_exit_status(ctx, status)?;
        }
        abi::emit_call_label(ctx.emitter, "__rt_ob_flush_all");
        crate::codegen::frame::emit_web_handler_epilogue(ctx);
        return Ok(());
    }
    let Some(status) = inst.operands.first().copied() else {
        if ctx.shared.instrument.is_on() && !ctx.module.web {
            // Shutdown functions and output handlers are PHP calls and must finish
            // inside the still-open exact stack before the termination hook closes it.
            abi::emit_shutdown_functions_call(ctx.emitter, false);
            abi::emit_call_label(ctx.emitter, "__rt_ob_flush_all");
            crate::codegen::frame::emit_instr_terminate(ctx);
        }
        emit_exit_zero(ctx);
        return Ok(());
    };
    let status_ty = ctx.value_php_type(status)?.codegen_repr();
    let strict_php = super::super::instruction_helpers::instruction_strict_php_profile(inst);
    match status_ty {
        PhpType::Str => {
            ctx.load_value_to_result(status)?;
            abi::emit_write_stdout(ctx.emitter, &PhpType::Str);
            emit_exit_zero(ctx);
        }
        PhpType::Int | PhpType::Bool | PhpType::False => {
            ctx.load_value_to_result(status)?;
            emit_dynamic_exit(ctx);
        }
        PhpType::Float => {
            ctx.load_value_to_result(status)?;
            lower_weak_float_exit(ctx)?;
        }
        PhpType::Void => {
            emit_null_exit_deprecation(ctx);
            emit_exit_zero(ctx);
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(status)?;
            lower_tagged_scalar_exit(ctx, strict_php)?;
        }
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(status)?;
            lower_mixed_exit(ctx, status, strict_php)?;
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            super::super::exceptions::emit_type_error(
                ctx,
                "exit(): Argument #1 ($status) must be of type string|int, array given",
            );
        }
        PhpType::Object(_) => {
            ctx.load_value_to_result(status)?;
            if strict_php {
                // Strict `string|int` validation names the runtime class, like the boxed path.
                crate::codegen::lower_inst::runtime_class_messages::emit_runtime_class_name_to_string_result(
                    ctx,
                    abi::int_result_reg(ctx.emitter),
                    "object",
                );
                crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_prefix(
                    ctx,
                    "exit(): Argument #1 ($status) must be of type string|int, ",
                );
                crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_suffix(ctx, " given");
                super::super::exceptions::emit_type_error_from_string_result(ctx);
            } else {
                // Weak mode converts a stringable object through `__toString()`; a class
                // without one keeps PHP's `string|int` TypeError. The loaded pointer is in
                // the result register, while the tostring dispatcher takes it in the
                // unboxed payload register.
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("mov x1, x0");                  // pass the raw object payload to the tostring dispatcher
                        crate::codegen::lower_inst::conversions::emit_object_tostring_or_exit_error(
                            ctx, status, "x1",
                        )?;
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction("mov rdi, rax");                // pass the raw object payload to the tostring dispatcher
                        crate::codegen::lower_inst::conversions::emit_object_tostring_or_exit_error(
                            ctx, status, "rdi",
                        )?;
                    }
                }
                emit_exit_zero(ctx);
            }
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "exit status for PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Leaves the integer process status of `exit(status)` in the integer result register.
///
/// php's `exit(string|int $status)` PRINTS a string status and ends with status 0; only an int
/// is a status. A boxed (`mixed`/union) status is therefore dispatched on its run-time tag: a
/// string payload is written to the output and yields 0, every other payload goes through
/// `__rt_mixed_cast_int`. A statically typed string is printed the same way.
fn emit_exit_status(ctx: &mut FunctionContext<'_>, status: ValueId) -> Result<()> {
    let status_ty = ctx.value_php_type(status)?.codegen_repr();
    match status_ty {
        PhpType::Mixed | PhpType::Union(_) => {
            let not_string = ctx.next_label("exit_status_not_string");
            let done = ctx.next_label("exit_status_done");
            super::super::predicates::emit_mixed_tag_eq(ctx, status, 1)?;
            abi::emit_branch_if_int_result_zero(ctx.emitter, &not_string);
            super::super::conversions::emit_mixed_string_context_stdout(ctx, status)?;
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&not_string);
            ctx.load_value_to_result(status)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.emitter.label(&done);
        }
        PhpType::Str => {
            let loaded = ctx.load_value_to_result(status)?;
            super::super::output_values::emit_loaded_value_to_stdout(ctx, &loaded)?;
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        _ => {
            let loaded = ctx.load_value_to_result(status)?;
            require_integer_like(loaded, "exit status")?;
        }
    }
    Ok(())
}

/// Lowers environment enumeration and named lookups through target-aware runtime helpers.
///
/// A NAMED lookup boxes its result as string-or-false, which is what makes the two answers
/// distinguishable. Without that boxing the result was a plain string, so a variable that is
/// NOT SET came back as `""` — indistinguishable from one set to the empty string, and
/// `getenv($x) !== false`, which is the idiom for "is this set", was true for every name.
/// `__rt_getenv` reports "not set" as a null string pointer and every set value as an owned
/// heap copy, so `box_owned_string_or_false_result` is the boxing that matches its contract.
pub(crate) fn lower_getenv(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "getenv", 0, 2)?;
    // No name — including an omitted default, a null literal, and
    // `getenv(local_only: true)` which materializes that default — means "the
    // whole environment": a different runtime answer, and a different type.
    if inst.operands.is_empty() {
        return emit_getenv_all_result(ctx, inst);
    }
    // `local_only` is accepted and evaluated, then ignored. Measured against
    // `php -n` in the CLI SAPI: `getenv($n)` and `getenv($n, true)` agree for a
    // shell variable, a `putenv` one and `PATH`, and `getenv() == getenv(null,
    // true)`. There is no environment here separate from the process's, so the
    // flag selects between two identical sources. It is still evaluated, because
    // an argument PHP would evaluate must not be skipped for its side effects.
    if let Some(local_only) = inst.operands.get(1).copied() {
        ctx.load_value_to_result(local_only)?;
    }
    let name = expect_operand(inst, 0)?;
    let name_ty = ctx.value_php_type(name)?;
    if matches!(name_ty.codegen_repr(), PhpType::Void) {
        return emit_getenv_all_result(ctx, inst);
    }
    if matches!(name_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar) {
        let all = ctx.next_label("getenv_all");
        let done = ctx.next_label("getenv_done");
        super::super::predicates::emit_is_null_result(ctx, name)?;
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &all);
        emit_getenv_named_result(ctx, inst)?;
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&all);
        emit_getenv_all_result(ctx, inst)?;
        ctx.emitter.label(&done);
        return Ok(());
    }
    emit_getenv_named_result(ctx, inst)
}

/// Converts a non-null name, releases any conversion result, and boxes the owned lookup result.
fn emit_getenv_named_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = expect_operand(inst, 0)?;
    let converted = matches!(ctx.value_php_type(name)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    if converted {
        super::super::conversions::emit_mixed_string_context_result(ctx, name)?;
        // String casts can allocate or invoke __toString; keep the returned storage until lookup ends.
        abi::emit_push_reg(ctx.emitter, ptr);
    } else {
        super::strings::load_string_arg_to_regs(ctx, inst, 0, "getenv", ptr, len)?;
    }
    abi::emit_call_label(ctx.emitter, "__rt_getenv");
    super::io::box_owned_string_or_false_result(ctx, "getenv");
    if converted {
        let result = abi::int_result_reg(ctx.emitter);
        emit_store_result_to_scratch(ctx, 8);
        emit_load_scratch_to_reg(ctx, result, 0);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        emit_load_scratch_to_reg(ctx, result, 8);
        emit_scratch_release(ctx, 16);
    }
    store_if_result(ctx, inst)
}

/// Emits `__rt_getenv_all` and boxes the returned hash as a Mixed associative array.
fn emit_getenv_all_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_getenv_all");
    // A raw hash pointer is not yet a PHP value: it has to be boxed as a
    // Mixed cell, exactly as `getdate` and `stat` do with theirs.
    emit_box_hash_pointer_as_assoc_mixed(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `putenv(assignment)`, rejecting invalid syntax before dispatching to libc.
pub(crate) fn lower_putenv(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "putenv", 1)?;
    let assignment = expect_operand(inst, 0)?;
    require_string(ctx.load_value_to_result(assignment)?.codegen_repr(), "putenv assignment")?;
    emit_putenv_syntax_guard(ctx);
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_putenv_aarch64(ctx),
        Arch::X86_64 => lower_putenv_x86_64(ctx),
    }
    store_if_result(ctx, inst)
}

/// Lowers `php_uname(mode?)` through the target-aware uname runtime helper.
pub(crate) fn lower_php_uname(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "php_uname", 0, 1)?;
    if let Some(mode) = inst.operands.first().copied() {
        require_string(ctx.load_value_to_result(mode)?.codegen_repr(), "php_uname mode")?;
    } else {
        let (label, len) = ctx.data.add_string(b"a");
        let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
        abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
        abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    }
    abi::emit_call_label(ctx.emitter, "__rt_php_uname");
    store_if_result(ctx, inst)
}

/// Lowers `error_log()` through the stderr-oriented runtime helper.
pub(crate) fn lower_error_log(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "error_log", 1, 4)?;
    let message = expect_operand(inst, 0)?;
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    super::strings::load_value_as_string_to_regs(
        ctx,
        message,
        "error_log message",
        ptr_reg,
        len_reg,
    )?;
    abi::emit_call_label(ctx.emitter, "__rt_error_log");
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    store_if_result(ctx, inst)
}

/// Lowers `exec(command)` by capturing shell stdout through the shared runtime helper.
pub(crate) fn lower_exec(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_shell_exec_like(ctx, inst, "exec")
}

/// Lowers `shell_exec(command)` by capturing shell stdout through the shared runtime helper.
pub(crate) fn lower_shell_exec(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_shell_exec_like(ctx, inst, "shell_exec")
}

/// Lowers `system(command)` through libc `system()` and returns the compiler's empty string result.
pub(crate) fn lower_system(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_direct_system_call(ctx, inst, "system", true)
}

/// Lowers `passthru(command)` through libc `system()` for direct stdout passthrough.
pub(crate) fn lower_passthru(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_direct_system_call(ctx, inst, "passthru", false)
}

/// Lowers shell-capturing process builtins that return a PHP string.
fn lower_shell_exec_like(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    super::ensure_arg_count(inst, name, 1)?;
    let command = expect_operand(inst, 0)?;
    require_string(ctx.load_value_to_result(command)?.codegen_repr(), "shell command")?;
    abi::emit_call_label(ctx.emitter, "__rt_shell_exec");
    store_if_result(ctx, inst)
}

/// Lowers stdout-passthrough process builtins that execute a command via libc `system()`.
fn lower_direct_system_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    returns_empty_string: bool,
) -> Result<()> {
    super::ensure_arg_count(inst, name, 1)?;
    let command = expect_operand(inst, 0)?;
    require_string(ctx.load_value_to_result(command)?.codegen_repr(), "system command")?;
    abi::emit_call_label(ctx.emitter, "__rt_cstr");
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the null-terminated shell command to libc system()
    }
    ctx.emitter.bl_c(if ctx.module.web_application { "elephc_web_application_system" } else { "system" });
    if returns_empty_string {
        emit_empty_string_result(ctx);
    }
    store_if_result(ctx, inst)
}

/// Materializes the legacy empty-string return value used after `system()`.
fn emit_empty_string_result(ctx: &mut FunctionContext<'_>) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
}

/// Ends the program with status zero: the exit a string, null or object status takes after it
/// has printed what it prints.
pub(in crate::codegen) fn emit_exit_zero(ctx: &mut FunctionContext<'_>) {
    if ctx.module.web {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        emit_dynamic_exit(ctx);
    } else {
        abi::emit_exit(ctx.emitter, 0);
    }
}

/// Raises the request-ending unwind of a `--web` handler's `exit()`/`die()`.
///
/// php ends the request, not the server: output so far is sent, destructors run, and the next
/// request is served. The status is in the integer result register. A handler chain that has a
/// catch-all (every request body does) receives an `Error` the throw helper aims at the oldest
/// handler, past every user `catch` and `finally` (php runs neither on exit), after the bridge
/// is told an exit is in flight. With no handler to land in (the master's preload, a bootstrap
/// outside the catch-all) this falls through to the process exit the caller emits next, with
/// the status back in the result register.
fn emit_web_exit_unwind(ctx: &mut FunctionContext<'_>) {
    let fallback = ctx.next_label("web_exit_no_handler");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x19, x0");                             // keep the exit status in a callee-saved register across the checks
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_handler_top", 0);
            ctx.emitter.instruction(&format!("cbz x9, {fallback}"));            // no handler to land in: exit the process as before
            ctx.emitter.instruction("mov x0, x19");                             // the bridge is told the exit status
            ctx.emitter.bl_c("elephc_web_exit_begin");
            ctx.emitter.instruction(&format!("cbz x0, {fallback}"));            // a forked child is not the request: it exits as a process
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rbx, rax");                            // keep the exit status in a callee-saved register across the checks
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("test r10, r10");                           // is any exception handler active?
            ctx.emitter.instruction(&format!("jz {fallback}"));                 // no handler to land in: exit the process as before
            ctx.emitter.instruction("mov rdi, rbx");                            // the bridge is told the exit status
            ctx.emitter.instruction("and rsp, -16");                            // realign the stack for the bridge call (this path never returns)
            ctx.emitter.bl_c("elephc_web_exit_begin");
            ctx.emitter.instruction("test rax, rax");                           // did the bridge accept the request-ending unwind?
            ctx.emitter.instruction(&format!("jz {fallback}"));                 // a forked child is not the request: it exits as a process
        }
    }
    super::super::exceptions::emit_error(ctx, "exit");
    ctx.emitter.label(&fallback);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x19");                             // hand the status back to the process exit sequence
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rbx");                            // hand the status back to the process exit sequence
        }
    }
}

/// Emits a process-exit sequence using the already-loaded integer result register.
fn emit_dynamic_exit(ctx: &mut FunctionContext<'_>) {
    if ctx.module.web {
        emit_web_exit_unwind(ctx);
    }
    abi::emit_cdylib_exit_escape(ctx.emitter);
    match (ctx.emitter.target.platform, ctx.emitter.target.arch) {
        (Platform::MacOS, Arch::AArch64) | (Platform::Linux, Arch::AArch64) => {
            ctx.emitter.instruction("mov x19, x0");                             // stash the exit code in a callee-saved register (this path never returns)
            abi::emit_shutdown_functions_call(ctx.emitter, false);
            ctx.emitter.instruction("bl __rt_ob_flush_all");                    // drain still-active output buffers to stdout before terminating
            if ctx.emitter.exit_hook.is_some() {
                ctx.emitter.instruction("mov x0, x19");                         // the exit hook is told the exit status
            }
            abi::emit_exit_hook(ctx.emitter);
            crate::codegen::frame::emit_instr_terminate(ctx);
            ctx.emitter.instruction("mov x0, x19");                             // restore the exit code into the syscall argument register
            ctx.emitter.syscall(1);
        }
        (Platform::Linux, Arch::X86_64) => {
            ctx.emitter.instruction("mov rbx, rax");                            // stash the exit code in a callee-saved register (this path never returns)
            ctx.emitter.instruction("and rsp, -16");                            // realign the stack for the flush call (this path never returns)
            abi::emit_shutdown_functions_call(ctx.emitter, false);
            ctx.emitter.instruction("call __rt_ob_flush_all");                  // drain still-active output buffers to stdout before terminating
            if ctx.emitter.exit_hook.is_some() {
                ctx.emitter.instruction("mov rdi, rbx");                        // the exit hook is told the exit status
            }
            abi::emit_exit_hook(ctx.emitter);
            crate::codegen::frame::emit_instr_terminate(ctx);
            ctx.emitter.instruction("mov rdi, rbx");                            // move the computed exit code into the SysV first-argument register
            ctx.emitter.instruction("mov eax, 60");                             // Linux x86_64 syscall 60 = exit
            ctx.emitter.instruction("syscall");                                 // terminate the process through the Linux x86_64 syscall ABI
        }
        (Platform::MacOS, Arch::X86_64) => {
            panic!("exit() is not implemented yet for target macos-x86_64");
        }
        (Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

/// Raises PHP 8's catchable `ValueError` for an empty assignment or one beginning with `=`.
fn emit_putenv_syntax_guard(ctx: &mut FunctionContext<'_>) {
    let invalid = ctx.next_label("putenv_invalid");
    let valid = ctx.next_label("putenv_valid");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- reject invalid environment assignment syntax before libc --
            ctx.emitter.instruction(&format!("cbz x2, {}", invalid));           // reject an empty assignment before reading its first byte
            ctx.emitter.instruction("ldrb w3, [x1]");                           // inspect the first assignment byte before any libc call
            ctx.emitter.instruction("cmp w3, #61");                             // PHP rejects environment names beginning with '='
            ctx.emitter.instruction(&format!("b.ne {}", valid));                // a nonempty name may proceed to set or unset dispatch
        }
        Arch::X86_64 => {
            // -- reject invalid environment assignment syntax before libc --
            ctx.emitter.instruction("test rdx, rdx");                           // reject an empty assignment before reading its first byte
            ctx.emitter.instruction(&format!("jz {}", invalid));                // an empty assignment has no valid environment name
            ctx.emitter.instruction("cmp BYTE PTR [rax], 61");                  // PHP rejects environment names beginning with '='
            ctx.emitter.instruction(&format!("jne {}", valid));                 // a nonempty name may proceed to set or unset dispatch
        }
    }
    ctx.emitter.label(&invalid);
    super::super::exceptions::emit_value_error(
        ctx,
        "putenv(): Argument #1 ($assignment) must have a valid syntax",
    );
    ctx.emitter.label(&valid);
}

/// Unsets a bare environment name using an allocated C string, frees the copy,
/// and preserves libc's status across cleanup on every supported target.
fn lower_putenv_unset(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let argument_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);

    // -- keep the full null-terminated name alive until unsetenv returns --
    abi::emit_call_label(ctx.emitter, "__rt_str_to_cstr");
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_reg_move(ctx.emitter, argument_reg, result_reg);
    ctx.emitter.bl_c("unsetenv");

    // -- release the temporary copy on both success and failure --
    abi::emit_store_to_sp(ctx.emitter, result_reg, 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 8);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Emits AArch64 `putenv()`, using `unsetenv()` when the argument has no equals sign.
fn lower_putenv_aarch64(ctx: &mut FunctionContext<'_>) {
    let scan_loop = ctx.next_label("putenv_scan");
    let set_variable = ctx.next_label("putenv_set");
    let unset_variable = ctx.next_label("putenv_unset");
    let done = ctx.next_label("putenv_done");
    let copy_loop = ctx.next_label("putenv_copy");
    let copy_done = ctx.next_label("putenv_copy_done");
    let out_of_memory = ctx.next_label("putenv_oom");
    ctx.emitter.instruction("mov x3, #0");                                      // start scanning the argument for PHP's assignment separator
    ctx.emitter.label(&scan_loop);
    ctx.emitter.instruction("cmp x3, x2");                                      // a bare name unsets the environment variable
    ctx.emitter.instruction(&format!("b.ge {}", unset_variable));               // no separator was found, so follow PHP's unset form
    ctx.emitter.instruction("ldrb w4, [x1, x3]");                               // inspect one argument byte without changing the string result registers
    ctx.emitter.instruction("cmp w4, #61");                                     // ASCII '=' selects libc putenv()
    ctx.emitter.instruction(&format!("b.eq {}", set_variable));                 // preserve the assignment string for libc putenv()
    ctx.emitter.instruction(&format!("cbz w4, {}", unset_variable));            // php's strchr() stops at a NUL byte, so the rest cannot hold the separator
    ctx.emitter.instruction("add x3, x3, #1");                                  // advance to the next argument byte
    ctx.emitter.instruction(&format!("b {}", scan_loop));                       // continue scanning for the assignment separator
    ctx.emitter.label(&unset_variable);
    lower_putenv_unset(ctx);
    ctx.emitter.instruction("cmp w0, #0");                                      // test the libc int status after releasing the name buffer
    ctx.emitter.instruction("cset x0, eq");                                     // widen libc's zero status into PHP true
    ctx.emitter.instruction(&format!("b {}", done));                            // join the assignment and unset result paths
    ctx.emitter.label(&set_variable);
    // libc keeps the pointer putenv() receives, so the buffer must outlive the PHP heap: a
    // `--web` worker wipes that arena between requests, and an arena copy left the environment
    // pointing at whatever the next request allocated there.
    ctx.emitter.instruction("add x0, x2, #1");                                  // allocate space for the environment string plus trailing null
    ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                         // preserve the source string pointer and length across malloc()
    ctx.emitter.bl_c("malloc");
    ctx.emitter.instruction("ldp x1, x2, [sp], #16");                           // restore the source string pointer and length after malloc()
    ctx.emitter.instruction(&format!("cbz x0, {}", out_of_memory));             // putenv() fails when no buffer could be allocated
    ctx.emitter.instruction("mov x3, x0");                                      // keep the persistent destination buffer for copying and putenv()
    ctx.emitter.instruction("mov x4, #0");                                      // start copying at byte offset zero
    ctx.emitter.label(&copy_loop);
    ctx.emitter.instruction("cmp x4, x2");                                      // compare the copied byte count with the source length
    ctx.emitter.instruction(&format!("b.ge {}", copy_done));                    // finish once every source byte has been persisted
    ctx.emitter.instruction("ldrb w5, [x1, x4]");                               // load one byte from the source environment assignment
    ctx.emitter.instruction("strb w5, [x3, x4]");                               // copy the byte into the persistent putenv buffer
    ctx.emitter.instruction("add x4, x4, #1");                                  // advance to the next source byte
    ctx.emitter.instruction(&format!("b {}", copy_loop));                       // continue copying the environment assignment
    ctx.emitter.label(&copy_done);
    ctx.emitter.instruction("strb wzr, [x3, x4]");                              // append the C null terminator required by putenv()
    ctx.emitter.instruction("mov x0, x3");                                      // pass the persistent environment buffer to putenv()
    ctx.emitter.bl_c("putenv");
    ctx.emitter.instruction("cmp x0, #0");                                      // compare libc putenv() status against success
    ctx.emitter.instruction("cset x0, eq");                                     // return true when putenv() accepted the assignment
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the allocation-failure result
    ctx.emitter.label(&out_of_memory);
    ctx.emitter.instruction("mov x0, #0");                                      // report PHP false when malloc() failed
    ctx.emitter.label(&done);
}

/// Emits x86_64 `putenv()`, using `unsetenv()` when the argument has no equals sign.
fn lower_putenv_x86_64(ctx: &mut FunctionContext<'_>) {
    let scan_loop = ctx.next_label("putenv_scan");
    let set_variable = ctx.next_label("putenv_set");
    let unset_variable = ctx.next_label("putenv_unset");
    let done = ctx.next_label("putenv_done");
    let copy_loop = ctx.next_label("putenv_copy");
    let copy_done = ctx.next_label("putenv_copy_done");
    let out_of_memory = ctx.next_label("putenv_oom");
    ctx.emitter.instruction("mov rcx, 0");                                      // start scanning the argument for PHP's assignment separator
    ctx.emitter.label(&scan_loop);
    ctx.emitter.instruction("cmp rcx, rdx");                                    // a bare name unsets the environment variable
    ctx.emitter.instruction(&format!("jae {}", unset_variable));                // no separator was found, so follow PHP's unset form
    ctx.emitter.instruction("mov r8b, BYTE PTR [rax + rcx]");                   // inspect one argument byte without changing the string result registers
    ctx.emitter.instruction("cmp r8b, 61");                                     // ASCII '=' selects libc putenv()
    ctx.emitter.instruction(&format!("je {}", set_variable));                   // preserve the assignment string for libc putenv()
    ctx.emitter.instruction("test r8b, r8b");                                   // php's strchr() stops at a NUL byte, so the rest cannot hold the separator
    ctx.emitter.instruction(&format!("jz {}", unset_variable));                 // an embedded NUL ends the name: follow PHP's unset form
    ctx.emitter.instruction("add rcx, 1");                                      // advance to the next argument byte
    ctx.emitter.instruction(&format!("jmp {}", scan_loop));                     // continue scanning for the assignment separator
    ctx.emitter.label(&unset_variable);
    lower_putenv_unset(ctx);
    ctx.emitter.instruction("cmp eax, 0");                                      // test the libc int status after releasing the name buffer
    ctx.emitter.instruction("sete al");                                         // encode libc's zero status as a boolean byte
    ctx.emitter.instruction("movzx rax, al");                                   // widen the boolean byte into the integer result register
    ctx.emitter.instruction(&format!("jmp {}", done));                          // join the assignment and unset result paths
    ctx.emitter.label(&set_variable);
    // libc keeps the pointer putenv() receives; see the AArch64 lowering for why it is malloc()ed.
    ctx.emitter.instruction("sub rsp, 16");                                     // reserve aligned spill space for the source string across malloc()
    ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                        // save the source environment string pointer
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                    // save the source environment string length
    ctx.emitter.instruction("mov rdi, rdx");                                    // seed the malloc() size from the source length
    ctx.emitter.instruction("add rdi, 1");                                      // allocate space for the environment string plus trailing null
    ctx.emitter.bl_c("malloc");
    ctx.emitter.instruction("mov rcx, QWORD PTR [rsp]");                        // restore the source environment string pointer
    ctx.emitter.instruction("mov r8, QWORD PTR [rsp + 8]");                     // restore the source environment string length
    ctx.emitter.instruction("add rsp, 16");                                     // release the temporary source string spill space
    ctx.emitter.instruction("test rax, rax");                                   // did malloc() return a buffer?
    ctx.emitter.instruction(&format!("jz {}", out_of_memory));                  // putenv() fails when no buffer could be allocated
    ctx.emitter.instruction("mov r9, rax");                                     // keep the persistent destination buffer for copying and putenv()
    ctx.emitter.instruction("mov r10, 0");                                      // start copying at byte offset zero
    ctx.emitter.label(&copy_loop);
    ctx.emitter.instruction("cmp r10, r8");                                     // compare the copied byte count with the source length
    ctx.emitter.instruction(&format!("jae {}", copy_done));                     // finish once every source byte has been persisted
    ctx.emitter.instruction("mov r11b, BYTE PTR [rcx + r10]");                  // load one byte from the source environment assignment
    ctx.emitter.instruction("mov BYTE PTR [r9 + r10], r11b");                   // copy the byte into the persistent putenv buffer
    ctx.emitter.instruction("add r10, 1");                                      // advance to the next source byte
    ctx.emitter.instruction(&format!("jmp {}", copy_loop));                     // continue copying the environment assignment
    ctx.emitter.label(&copy_done);
    ctx.emitter.instruction("mov BYTE PTR [r9 + r10], 0");                      // append the C null terminator required by putenv()
    ctx.emitter.instruction("mov rdi, r9");                                     // pass the persistent environment buffer to putenv()
    ctx.emitter.bl_c("putenv");
    ctx.emitter.instruction("cmp rax, 0");                                      // compare libc putenv() status against success
    ctx.emitter.instruction("sete al");                                         // return true when putenv() accepted the assignment
    ctx.emitter.instruction("movzx rax, al");                                   // widen the boolean byte into the integer result register
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the allocation-failure result
    ctx.emitter.label(&out_of_memory);
    ctx.emitter.instruction("xor eax, eax");                                    // report PHP false when malloc() failed
    ctx.emitter.label(&done);
}

/// Lowers a one-argument blocking libc call that receives an integer duration.
fn lower_unary_blocking_c_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    context: &str,
) -> Result<()> {
    super::ensure_arg_count(inst, name, 1)?;
    let duration = expect_operand(inst, 0)?;
    require_integer_like(load_value_to_first_int_arg(ctx, duration)?, context)?;
    ctx.emitter.bl_c(name);
    store_if_result(ctx, inst)
}

/// Loads a `date()` timestamp into the integer result register, reading the clock when it is
/// omitted or `null`.
///
/// The runtime formatters take a real timestamp and have no "current time" sentinel: `-1` is the
/// valid timestamp 1969-12-31 23:59:59 and must format as such, so "now" is resolved here.
fn load_date_timestamp(
    ctx: &mut FunctionContext<'_>,
    timestamp: Option<ValueId>,
) -> Result<()> {
    let Some(timestamp) = timestamp else {
        abi::emit_call_label(ctx.emitter, "__rt_time");
        return Ok(());
    };
    match ctx.value_php_type(timestamp)?.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            abi::emit_call_label(ctx.emitter, "__rt_time");
            Ok(())
        }
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(timestamp)?;
            Ok(())
        }
        // A boxed Mixed/Union timestamp (for example read from an associative array or produced by
        // a Mixed-typed expression) is unboxed to its integer value before formatting, matching
        // PHP's implicit integer coercion of the timestamp argument. The unboxed result lands in
        // the integer result register, which is where the formatter helper reads the timestamp.
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, timestamp)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            Ok(())
        }
        ty => Err(CodegenIrError::unsupported(format!(
            "date timestamp for PHP type {:?}",
            ty
        ))),
    }
}

/// Loads a date/strtotime string argument into the runtime helper's string
/// registers (ARM64 `x1`/`x2`, x86_64 `rdi`/`rsi`).
///
/// A plain `Str` is loaded directly. A boxed `Mixed`/`Union` value — for example a
/// `foreach` loop variable over a string array — is coerced through
/// `__rt_mixed_cast_string` (boxed pointer in the first integer-argument register;
/// result pointer/length in `x1`/`x2` on ARM64 and `rax`/`rdx` on x86_64) and then
/// moved into the canonical string registers. Other types keep the strict
/// `unsupported` diagnostic.
fn load_date_string_arg(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    context: &str,
) -> Result<()> {
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Str => match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.load_string_value_to_regs(value, "x1", "x2"),
            Arch::X86_64 => ctx.load_string_value_to_regs(value, "rdi", "rsi"),
        },
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            if ctx.emitter.target.arch == Arch::X86_64 {
                ctx.emitter.instruction("mov rdi, rax");                        // cast string pointer → first ABI string register
                ctx.emitter.instruction("mov rsi, rdx");                        // cast string length → second ABI string register
            }
            Ok(())
        }
        ty => require_string(ty, context),
    }
}

/// Saves the materialized date/strtotime string registers across timestamp
/// loading. Coercing a boxed Mixed timestamp clobbers the string registers, so
/// they are parked on the stack (16-byte aligned) and restored before the call.
fn stage_date_string_regs(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                 // stage date string pointer/length below the stack
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rsi");                                // stage date string length
            ctx.emitter.instruction("push rdi");                                // stage date string pointer (keeps the stack 16-byte aligned)
        }
    }
}

/// Restores the date/strtotime string registers staged by `stage_date_string_regs`.
fn unstage_date_string_regs(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldp x1, x2, [sp], #16");                   // restore date string pointer/length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("pop rdi");                                 // restore date string pointer
            ctx.emitter.instruction("pop rsi");                                 // restore date string length
        }
    }
}

/// Loads one integer-like runtime argument into a caller-selected register.
fn materialize_integer_arg(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    reg: &str,
    context: &str,
) -> Result<()> {
    require_integer_like(ctx.load_value_to_reg(value, reg)?, context)
}

/// Verifies a value can be passed as a date/time integer option.
fn require_integer_like(ty: PhpType, context: &str) -> Result<()> {
    if matches!(ty, PhpType::Int | PhpType::Bool) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        context,
        ty
    )))
}

/// Verifies a value can be passed as a date/time string argument.
fn require_string(ty: PhpType, context: &str) -> Result<()> {
    if ty == PhpType::Str {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        context,
        ty
    )))
}

/// Verifies that the builtin call has between the expected lowered operand counts.
fn ensure_arg_count_between(
    inst: &Instruction,
    name: &str,
    min: usize,
    max: usize,
) -> Result<()> {
    if (min..=max).contains(&inst.operands.len()) {
        return Ok(());
    }
    Err(CodegenIrError::invalid_module(format!(
        "{} expected {} to {} args, got {}",
        name,
        min,
        max,
        inst.operands.len()
    )))
}

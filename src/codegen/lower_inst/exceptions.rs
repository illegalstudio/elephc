//! Purpose:
//! Emits catchable built-in `Error` and `TypeError` objects for codegen guards.
//!
//! Called from:
//! - EIR instruction lowerers that detect PHP runtime type/null errors.
//!
//! Key details:
//! - Active handlers receive a normal throwable through `__rt_throw_current`.
//! - Unhandled errors keep a specific PHP-style fatal diagnostic instead of the
//!   runtime unwinder's generic uncaught-exception fallback.
//! - That diagnostic is written HERE, before the throwable is allocated, so it never reaches
//!   `__rt_report_uncaught_exception` and shares none of its logic. The exit status is therefore
//!   imported rather than spelled out: an uncaught `DivisionByZeroError` and an uncaught
//!   `throw new RuntimeException(...)` must not leave a script with different `$?` values.
//! - The ` in <file>:<line>` suffix and the following `Stack trace:` / `#0 {main}` /
//!   `  thrown in <file> on line <n>` block are printed only when the caller supplies a location.
//!   A guard that belongs to a statement the user wrote — a by-reference `foreach` over an
//!   iterator — passes the instruction's span and gets php's full report; a guard with no origin
//!   (an internal call site) keeps the previous single-line wording rather than inventing one.
//!   `emit_error_at()` / `emit_type_error_at()` / `emit_argument_count_error()` are the located
//!   entry points; `emit_error()` / `emit_type_error()` / `emit_value_error()` stay location-less.
//! - `emit_value_error_unless()` is the shared builtin argument-range guard: it keeps
//!   out-of-range arguments (empty separators, non-positive lengths, negative counts,
//!   oversized array lengths) from ever reaching a runtime helper that would read
//!   uninitialized memory, allocate an unrepresentable size, or loop forever, and raises
//!   reference PHP's catchable `ValueError` instead.
//! - `emit_value_error_from_string_result()` is the same guard outcome for php-src's
//!   `ValueError`s that interpolate the offending values into their wording, where the caller
//!   has already built the exact message at runtime.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen_support::runtime::UNCAUGHT_EXIT_STATUS;
use crate::ir::ValueId;

use super::super::context::FunctionContext;
use super::super::Result;

/// Throws a catchable PHP `Error` carrying a static message.
pub(in crate::codegen) fn emit_error(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_static_exception(ctx, "Error", "_spl_error_class_id", message);
}

/// Throws a catchable PHP `TypeError` carrying a static message.
pub(in crate::codegen) fn emit_type_error(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_static_exception(ctx, "TypeError", "_spl_type_error_class_id", message);
}

/// Throws a catchable PHP `ValueError` carrying a static message.
///
/// Reference PHP raises this `Error` subclass — not a fatal — when a builtin argument has
/// the right type but a value the function cannot honor (`str_pad()` with an empty pad
/// string, `str_split()` with a non-positive chunk length, `str_repeat()` with a negative
/// count, `explode()` with an empty separator, `array_fill()` with a negative count,
/// `random_int()` with `$min > $max`). `catch (ValueError $e)`, `catch (Error $e)`, and
/// `catch (Throwable $e)` all match; callers pass php-src's own verbatim wording.
pub(super) fn emit_value_error(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_static_exception(ctx, "ValueError", "_spl_value_error_class_id", message);
}

/// The register condition a materialized builtin argument must satisfy to skip its
/// `ValueError`.
///
/// The register is inspected right before the runtime helper call, while the argument
/// still sits in its target ABI register, so the same guard works for every supported
/// target without re-materializing the operand.
pub(super) enum ValueGuard<'a> {
    /// The 64-bit register, read as a signed integer, must be `>= minimum`
    /// (`str_split()` chunk length, `str_repeat()`/`array_fill()` counts).
    SignedAtLeast(&'a str, i64),
    /// The 64-bit register, read as a signed integer, must be `<= maximum`
    /// (`array_fill()`'s `$count` ceiling).
    ///
    /// The bound is materialized into a scratch register first, so a limit wider than the
    /// target's compare-immediate encoding (`INT_MAX` does not fit AArch64's 12-bit form)
    /// is still checked exactly instead of being truncated by the assembler.
    SignedAtMost(&'a str, i64),
    /// The 64-bit register, read as a signed integer, must satisfy
    /// `-maximum <= value <= maximum` (`array_pad()`'s `$length` magnitude).
    ///
    /// The bound is checked on the signed argument itself rather than on `abs(value)`
    /// so `PHP_INT_MIN`, whose magnitude is not representable, fails the guard instead
    /// of wrapping back to a negative "absolute" length.
    SignedMagnitudeAtMost(&'a str, i64),
    /// The 64-bit register, read as a signed integer, must satisfy
    /// `minimum <= value <= maximum` (`round()`'s `$mode` enumeration).
    ///
    /// Both ends are inclusive; the guard is used for builtin arguments whose accepted
    /// values are a small contiguous set of PHP constants rather than a magnitude limit.
    SignedInRange(&'a str, i64, i64),
    /// The 64-bit register must not hold the given immediate (`range()`'s zero `$step`).
    NotEqualToImmediate(&'a str, i64),
    /// The first register, read as a signed integer, must be `>= 0` unless the second
    /// register is signed-greater-or-equal to the third (`range()`'s `$step` sign rule).
    ///
    /// PHP only rejects a negative `$step` for an INCREASING range: `range(5, 1, -2)` is
    /// valid while `range(1, 5, -2)` is a `ValueError`. The guard therefore passes as soon
    /// as `start >= end`, and only then checks the sign of the step.
    NonNegativeUnlessSignedBelow(&'a str, &'a str, &'a str),
    /// `|first|` must not exceed the UNSIGNED width the second and third registers span,
    /// unless those two are equal (`range()`'s `$step` magnitude rule).
    ///
    /// PHP rejects a `$step` wider than the interval its endpoints span, but a degenerate
    /// `range($x, $x, $step)` always yields `[$x]` no matter how large the step is, so an
    /// equal pair short-circuits the check. The unsigned comparison makes `PHP_INT_MIN`
    /// (whose negation is itself) read as wider than every span instead of wrapping back
    /// into a negative "magnitude" that would slip past a signed compare.
    ///
    /// The endpoints are ordered before the width is taken, and the subtraction that follows
    /// is read as unsigned, exactly like php-src's `(zend_ulong) (high - low)`. Taking a
    /// signed absolute of the raw difference instead would report `range(PHP_INT_MIN,
    /// PHP_INT_MAX, 2)` as a span of `1` and reject it, where PHP spans `2^64 - 1` and goes on
    /// to reject the range for its size instead.
    MagnitudeWithinSpan(&'a str, &'a str, &'a str),
}

/// Throws a catchable PHP `ValueError` unless the guarded register satisfies `guard`.
///
/// Emits the compare/branch pair for the active target, falls through to the throw
/// sequence when the guard fails, and leaves the caller's continuation label in place so
/// the runtime helper call that follows only ever runs with an in-range argument.
pub(super) fn emit_value_error_unless(
    ctx: &mut FunctionContext<'_>,
    guard: ValueGuard<'_>,
    message: &str,
) {
    let ok_label = ctx.next_label("value_guard_ok");
    match (ctx.emitter.target.arch, &guard) {
        (Arch::AArch64, ValueGuard::SignedAtLeast(reg, minimum)) => {
            ctx.emitter.instruction(&format!("cmp {}, #{}", reg, minimum));     // compare the materialized argument against its PHP minimum
            ctx.emitter.instruction(&format!("b.ge {}", ok_label));             // an argument at or above the minimum is in range
        }
        (Arch::X86_64, ValueGuard::SignedAtLeast(reg, minimum)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", reg, minimum));      // compare the materialized argument against its PHP minimum
            ctx.emitter.instruction(&format!("jge {}", ok_label));              // an argument at or above the minimum is in range
        }
        (Arch::AArch64, ValueGuard::SignedAtMost(reg, maximum)) => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", *maximum);
            ctx.emitter.instruction(&format!("cmp {}, x9", reg));               // compare the materialized argument against its PHP maximum
            ctx.emitter.instruction(&format!("b.le {}", ok_label));             // an argument at or below the maximum is in range
        }
        (Arch::X86_64, ValueGuard::SignedAtMost(reg, maximum)) => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", *maximum);
            ctx.emitter.instruction(&format!("cmp {}, r10", reg));              // compare the materialized argument against its PHP maximum
            ctx.emitter.instruction(&format!("jle {}", ok_label));              // an argument at or below the maximum is in range
        }
        (Arch::AArch64, ValueGuard::SignedMagnitudeAtMost(reg, maximum)) => {
            let fail_label = ctx.next_label("value_guard_fail");
            ctx.emitter.instruction(&format!("mov x9, #{}", maximum));          // materialize the largest magnitude PHP accepts for this argument
            ctx.emitter.instruction(&format!("cmp {}, x9", reg));               // compare the materialized argument against the positive bound
            ctx.emitter.instruction(&format!("b.gt {}", fail_label));           // a value above the bound is out of range
            ctx.emitter.instruction(&format!("cmn {}, x9", reg));               // compare the materialized argument against the negated bound
            ctx.emitter.instruction(&format!("b.ge {}", ok_label));             // a value at or above the negated bound is in range
            ctx.emitter.label(&fail_label);
        }
        (Arch::X86_64, ValueGuard::SignedMagnitudeAtMost(reg, maximum)) => {
            let fail_label = ctx.next_label("value_guard_fail");
            ctx.emitter.instruction(&format!("cmp {}, {}", reg, maximum));      // compare the materialized argument against the positive bound
            ctx.emitter.instruction(&format!("jg {}", fail_label));             // a value above the bound is out of range
            ctx.emitter.instruction(&format!("cmp {}, -{}", reg, maximum));     // compare the materialized argument against the negated bound
            ctx.emitter.instruction(&format!("jge {}", ok_label));              // a value at or above the negated bound is in range
            ctx.emitter.label(&fail_label);
        }
        (Arch::AArch64, ValueGuard::SignedInRange(reg, minimum, maximum)) => {
            let fail_label = ctx.next_label("value_guard_fail");
            ctx.emitter.instruction(&format!("cmp {}, #{}", reg, minimum));     // compare the materialized argument against the inclusive lower bound
            ctx.emitter.instruction(&format!("b.lt {}", fail_label));           // a value below the range is rejected
            ctx.emitter.instruction(&format!("cmp {}, #{}", reg, maximum));     // compare the materialized argument against the inclusive upper bound
            ctx.emitter.instruction(&format!("b.le {}", ok_label));             // a value at or below the upper bound is in range
            ctx.emitter.label(&fail_label);
        }
        (Arch::X86_64, ValueGuard::SignedInRange(reg, minimum, maximum)) => {
            let fail_label = ctx.next_label("value_guard_fail");
            ctx.emitter.instruction(&format!("cmp {}, {}", reg, minimum));      // compare the materialized argument against the inclusive lower bound
            ctx.emitter.instruction(&format!("jl {}", fail_label));             // a value below the range is rejected
            ctx.emitter.instruction(&format!("cmp {}, {}", reg, maximum));      // compare the materialized argument against the inclusive upper bound
            ctx.emitter.instruction(&format!("jle {}", ok_label));              // a value at or below the upper bound is in range
            ctx.emitter.label(&fail_label);
        }
        (Arch::AArch64, ValueGuard::NotEqualToImmediate(reg, forbidden)) => {
            ctx.emitter.instruction(&format!("cmp {}, #{}", reg, forbidden));   // compare the materialized argument against the value PHP forbids
            ctx.emitter.instruction(&format!("b.ne {}", ok_label));             // any other value is accepted
        }
        (Arch::X86_64, ValueGuard::NotEqualToImmediate(reg, forbidden)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", reg, forbidden));    // compare the materialized argument against the value PHP forbids
            ctx.emitter.instruction(&format!("jne {}", ok_label));              // any other value is accepted
        }
        (Arch::AArch64, ValueGuard::NonNegativeUnlessSignedBelow(reg, low, high)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", low, high));         // is the interval decreasing or degenerate?
            ctx.emitter.instruction(&format!("b.ge {}", ok_label));             // a decreasing interval accepts either step sign
            ctx.emitter.instruction(&format!("cmp {}, #0", reg));               // an increasing interval needs a positive step
            ctx.emitter.instruction(&format!("b.gt {}", ok_label));             // a strictly positive step is in range
        }
        (Arch::X86_64, ValueGuard::NonNegativeUnlessSignedBelow(reg, low, high)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", low, high));         // is the interval decreasing or degenerate?
            ctx.emitter.instruction(&format!("jge {}", ok_label));              // a decreasing interval accepts either step sign
            ctx.emitter.instruction(&format!("cmp {}, 0", reg));                // an increasing interval needs a positive step
            ctx.emitter.instruction(&format!("jg {}", ok_label));               // a strictly positive step is in range
        }
        (Arch::AArch64, ValueGuard::MagnitudeWithinSpan(reg, low, high)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", low, high));         // is the interval degenerate?
            ctx.emitter.instruction(&format!("b.eq {}", ok_label));             // a single-point interval accepts any step magnitude
            ctx.emitter.instruction(&format!("csel x9, {}, {}, le", low, high));// x9 = the smaller of the two endpoints
            ctx.emitter.instruction(&format!("csel x10, {}, {}, le", high, low)); // x10 = the larger of the two endpoints
            ctx.emitter.instruction("sub x9, x10, x9");                         // x9 = high - low, the spanned interval as an unsigned width
            ctx.emitter.instruction(&format!("cmp {}, #0", reg));               // is the guarded argument negative?
            ctx.emitter.instruction(&format!("cneg x10, {}, lt", reg));         // x10 = |argument|, its unsigned magnitude
            ctx.emitter.instruction("cmp x10, x9");                             // compare the argument magnitude against the spanned width
            ctx.emitter.instruction(&format!("b.ls {}", ok_label));             // an unsigned magnitude within the span is in range
        }
        (Arch::X86_64, ValueGuard::MagnitudeWithinSpan(reg, low, high)) => {
            ctx.emitter.instruction(&format!("cmp {}, {}", low, high));         // is the interval degenerate?
            ctx.emitter.instruction(&format!("je {}", ok_label));               // a single-point interval accepts any step magnitude
            ctx.emitter.instruction(&format!("mov r10, {}", low));              // stage the first endpoint before ordering the pair
            ctx.emitter.instruction(&format!("mov r11, {}", high));             // stage the second endpoint before ordering the pair
            ctx.emitter.instruction(&format!("cmovg r10, {}", high));           // r10 = the smaller of the two endpoints
            ctx.emitter.instruction(&format!("cmovg r11, {}", low));            // r11 = the larger of the two endpoints
            ctx.emitter.instruction("sub r11, r10");                            // r11 = high - low, the spanned interval as an unsigned width
            ctx.emitter.instruction(&format!("mov r10, {}", reg));              // stage the guarded argument before normalizing its magnitude
            ctx.emitter.instruction("neg r10");                                 // negate the guarded argument so a negative one yields its magnitude
            ctx.emitter.instruction(&format!("test {}, {}", reg, reg));         // is the guarded argument negative?
            ctx.emitter.instruction(&format!("cmovns r10, {}", reg));           // r10 = |argument|, its unsigned magnitude
            ctx.emitter.instruction("cmp r10, r11");                            // compare the argument magnitude against the spanned width
            ctx.emitter.instruction(&format!("jbe {}", ok_label));              // an unsigned magnitude within the span is in range
        }
    }
    emit_value_error(ctx, message);
    ctx.emitter.label(&ok_label);
}

/// Throws a catchable PHP `DivisionByZeroError` carrying a static message.
///
/// Reference PHP raises this `ArithmeticError` subclass — not a bare fatal — for a
/// zero divisor, so `catch (DivisionByZeroError $e)`, `catch (ArithmeticError $e)`,
/// `catch (Error $e)`, and `catch (Throwable $e)` all match. Callers pass php-src's
/// own wording (`"Division by zero"` / `"Modulo by zero"`).
pub(super) fn emit_division_by_zero_error(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_static_exception(
        ctx,
        "DivisionByZeroError",
        "_spl_division_by_zero_error_class_id",
        message,
    );
}

/// Throws a catchable PHP `ArithmeticError` carrying a static message.
///
/// Reference PHP raises this for arithmetic that has no representable result but is not a
/// division by zero — currently `<<`/`>>` with a negative shift count
/// (`ArithmeticError: Bit shift by negative number`). `catch (ArithmeticError $e)`,
/// `catch (Error $e)`, and `catch (Throwable $e)` all match; `DivisionByZeroError` does not.
pub(super) fn emit_arithmetic_error(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_static_exception(
        ctx,
        "ArithmeticError",
        "_spl_arithmetic_error_class_id",
        message,
    );
}

/// Throws a catchable PHP `ArgumentCountError` carrying a static message.
///
/// Reference PHP raises this `TypeError` subclass when a call passes fewer arguments than the
/// callee requires, so `catch (ArgumentCountError $e)`, `catch (TypeError $e)`, `catch (Error $e)`
/// and `catch (Throwable $e)` all match.
///
/// THE MESSAGE IS STATIC EVEN THOUGH THE CLASS IS NOT. `new $c(...)` picks its class at run time,
/// but each ladder arm is emitted for ONE class, and the argument count is the site's, so the
/// wording is fully known while lowering that arm. Callers use php-src's two shapes — see
/// `objects::dynamic_mixed_candidates::dynamic_new_mixed_arity_refusals`.
pub(super) fn emit_argument_count_error(
    ctx: &mut FunctionContext<'_>,
    message: &str,
    location: Option<(String, u32)>,
) {
    emit_static_exception_at(
        ctx,
        "ArgumentCountError",
        "_spl_argument_count_error_class_id",
        message,
        location,
    );
}

/// Throws a catchable PHP `Error` carrying a static message and a source location.
///
/// The located sibling of `emit_error`, for the codegen guards whose refusal belongs to a
/// statement the user wrote (a by-reference `foreach` over an iterator) rather than to an
/// internal call site. php reports that statement's own line, so the uncaught report ends in
/// ` in FILE:LINE` and `getLine()` answers when the error is caught.
pub(super) fn emit_error_at(
    ctx: &mut FunctionContext<'_>,
    message: &str,
    location: Option<(String, u32)>,
) {
    emit_static_exception_at(ctx, "Error", "_spl_error_class_id", message, location);
}

/// Throws a catchable PHP `TypeError` carrying a static message and a source location.
///
/// The located sibling of `emit_type_error`, for the same reason
/// `emit_argument_count_error` takes one: a `new $c(...)` refusal belongs to a `new` expression the
/// user wrote, so the report ends in ` in FILE:LINE` and `getLine()` answers when it is caught.
pub(super) fn emit_type_error_at(
    ctx: &mut FunctionContext<'_>,
    message: &str,
    location: Option<(String, u32)>,
) {
    emit_static_exception_at(ctx, "TypeError", "_spl_type_error_class_id", message, location);
}

/// Throws a catchable PHP `Error` whose message is a runtime string value.
pub(super) fn emit_error_value(ctx: &mut FunctionContext<'_>, message: ValueId) -> Result<()> {
    let (message_ptr_reg, message_len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(message, message_ptr_reg, message_len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, message_ptr_reg, message_len_reg);
    emit_uncaught_dynamic_throwable_fatal_if_no_handler(ctx, "Error");
    emit_dynamic_throwable_object(ctx, "_spl_error_class_id");
    Ok(())
}

/// Throws a catchable PHP `Error` whose message already sits in the string-result registers.
pub(super) fn emit_error_from_string_result(ctx: &mut FunctionContext<'_>) {
    let (message_ptr_reg, message_len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, message_ptr_reg, message_len_reg);
    emit_uncaught_dynamic_throwable_fatal_if_no_handler(ctx, "Error");
    emit_dynamic_throwable_object(ctx, "_spl_error_class_id");
}

/// Throws a catchable PHP `ValueError` whose message already sits in the string-result registers.
///
/// The static `emit_value_error()` covers the builtin guards whose wording is fixed. A few of
/// php-src's own `ValueError`s interpolate the offending values instead — `range()`'s
/// `"The supplied range exceeds the maximum array size: start=… end=… step=…"` is the one that
/// reaches here — so the caller builds the exact message at runtime and hands it over as a
/// persisted pointer/length pair. The uncaught diagnostic names `ValueError` just like the static
/// path, so an unhandled oversized range still reports PHP's error class rather than the
/// unwinder's generic fallback.
pub(super) fn emit_value_error_from_string_result(ctx: &mut FunctionContext<'_>) {
    let (message_ptr_reg, message_len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, message_ptr_reg, message_len_reg);
    emit_uncaught_dynamic_throwable_fatal_if_no_handler(ctx, "ValueError");
    emit_dynamic_throwable_object(ctx, "_spl_value_error_class_id");
}

/// Throws a catchable PHP `TypeError` whose message already sits in the string-result registers.
///
/// The static `emit_type_error()` covers the guards whose wording is fixed. PHP's `count()`
/// refusal names the offending class — `must be of type Countable|array, Foo given` — and that
/// class is only known at run time when the value arrives as a boxed `Mixed`, so the caller
/// composes the message and hands it over as a persisted pointer/length pair.
pub(super) fn emit_type_error_from_string_result(ctx: &mut FunctionContext<'_>) {
    let (message_ptr_reg, message_len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, message_ptr_reg, message_len_reg);
    emit_uncaught_dynamic_throwable_fatal_if_no_handler(ctx, "TypeError");
    emit_dynamic_throwable_object(ctx, "_spl_type_error_class_id");
}

/// Allocates one built-in throwable and transfers control to the standard unwinder.
fn emit_static_exception(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    class_id_symbol: &str,
    message: &str,
) {
    emit_static_exception_at(ctx, class_name, class_id_symbol, message, None);
}

/// Same, for an emitter that KNOWS the source location the throwable belongs to.
///
/// Most codegen-raised throwables have no user `new` behind them — an `ArithmeticError` from a
/// division, a `TypeError` from an argument check — so they carry no location, and PHP would name
/// the internal call site anyway. `new $c(...)` is different: the refusal belongs to a `new`
/// expression the user WROTE, and php reports it, so a caller holding the span passes it and gets
/// both halves php prints — the ` in FILE:LINE` suffix on the uncaught report, and a `getLine()`
/// that answers when the error is CAUGHT.
///
/// A `None` location keeps the previous bytes exactly: the creation-line slot is still cleared to
/// zero, which is what `sentinels::emit_throwable_creation_line_unknown` wrote there.
fn emit_static_exception_at(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    class_id_symbol: &str,
    message: &str,
    location: Option<(String, u32)>,
) {
    let suffix = match &location {
        Some((file, line)) => format!(" in {}:{}", file, line),
        None => String::new(),
    };
    let creation_line = location.as_ref().map_or(0, |(_, line)| *line);
    // Reference PHP continues an uncaught report with the throwable's trace and the re-stated
    // construction site. A LOCATED guard (a by-reference `foreach` over an iterator, a
    // runtime type refusal) publishes its stamped throwable and throws through the standard
    // unwinder: with no handler, the runtime report prints the location, the activation-chain
    // trace, and the thrown-in tail — which beats the `#0 {main}` frame this path used to
    // hardcode. An unlocated guard has no file to name, so it keeps its previous single-line
    // wording rather than fabricating one.
    if location.is_some() {
        // The throwable below is built either way; the throw label skips the inline fatal.
    } else {
        let fatal_message = format!("\nFatal error: Uncaught {}: {}{}\n", class_name, message, suffix);
        let (fatal_label, fatal_len) = ctx.data.add_string(fatal_message.as_bytes());
        emit_uncaught_exception_fatal_if_no_handler(ctx, &fatal_label, fatal_len);
    }

    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", 56); // compact Throwable: message/code/previous
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction("mov x9, #6");                              // heap kind 6 = throwable object instance
            ctx.emitter.instruction("str x9, [x0, #-8]");                       // stamp the allocation as a runtime object
            ctx.emitter.instruction("bl __rt_object_handle_acquire");           // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", class_id_symbol, 0);
            ctx.emitter.instruction("str x9, [x0]");                            // store the built-in throwable class id
            abi::emit_symbol_address(ctx.emitter, "x9", &message_label);
            ctx.emitter.instruction("str x9, [x0, #8]");                        // store the static exception message pointer
            abi::emit_load_int_immediate(ctx.emitter, "x9", message_len as i64);
            ctx.emitter.instruction("str x9, [x0, #16]");                       // store the exception message length
            ctx.emitter.instruction("str xzr, [x0, #24]");                      // exception code defaults to zero
            super::objects::throwable_new::emit_throwable_creation_line_aarch64(
                ctx,
                "x0",
                "x9",
                creation_line,
            );
            ctx.emitter.instruction("str xzr, [x0, #40]");                      // previous defaults to null
            abi::emit_store_reg_to_symbol(ctx.emitter, "x0", "_exc_value", 0);
            abi::emit_jump(ctx.emitter, "__rt_throw_current");
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rax", 56); // compact Throwable: message/code/previous
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 throwable heap kind
            ctx.emitter.instruction("mov QWORD PTR [rax - 8], r10");            // stamp the allocation as a runtime object
            ctx.emitter.instruction("call __rt_object_handle_acquire");         // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", class_id_symbol, 0);
            ctx.emitter.instruction("mov QWORD PTR [rax], r10");                // store the built-in throwable class id
            abi::emit_symbol_address(ctx.emitter, "r10", &message_label);
            ctx.emitter.instruction("mov QWORD PTR [rax + 8], r10");            // store the static exception message pointer
            abi::emit_load_int_immediate(ctx.emitter, "r10", message_len as i64);
            ctx.emitter.instruction("mov QWORD PTR [rax + 16], r10");           // store the exception message length
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], 0");             // exception code defaults to zero
            super::objects::throwable_new::emit_throwable_creation_line_x86_64(
                ctx,
                "rax",
                creation_line,
            );
            ctx.emitter.instruction("mov QWORD PTR [rax + 40], 0");             // previous defaults to null
            abi::emit_store_reg_to_symbol(ctx.emitter, "rax", "_exc_value", 0);
            abi::emit_jump(ctx.emitter, "__rt_throw_current");
        }
    }
}

/// Writes the specific uncaught diagnostic and exits when no catch handler is active.
fn emit_uncaught_exception_fatal_if_no_handler(
    ctx: &mut FunctionContext<'_>,
    fatal_label: &str,
    fatal_len: usize,
) {
    let throw_label = ctx.next_label("static_exception_throw");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_handler_top", 0);
            ctx.emitter.instruction(&format!("cbnz x9, {}", throw_label));      // use the standard unwinder when a catch handler is active
            // Drain buffered output first: PHP emits it before the report, and this path used to
            // exit without flushing, discarding everything a program had buffered. `bl` leaves sp
            // untouched, so the message slots read below are unaffected.
            ctx.emitter.instruction("bl __rt_ob_flush_all");                    // drain buffered output before the fatal report
            abi::emit_symbol_address(ctx.emitter, "x1", fatal_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", fatal_len as i64);
            ctx.emitter.instruction("mov x0, #1");                              // fd = stdout, where PHP writes this report
            ctx.emitter.syscall(4);
            emit_uncaught_exit(ctx);
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("test r10, r10");                           // check whether a catch handler is active
            ctx.emitter.instruction(&format!("jnz {}", throw_label));           // use the standard unwinder when a handler can receive the error
            // See the ARM64 path. rsp is SAVED and restored rather than simply aligned: the
            // dynamic form reads its message from temporary stack slots, which `and rsp, -16`
            // alone would move out from under it. r15 is callee-saved and the flush helper
            // touches no callee-saved register.
            ctx.emitter.instruction("mov r15, rsp");                            // stash the entry rsp in r15, which the flush helper preserves
            ctx.emitter.instruction("and rsp, -16");                            // realign the stack to the 16-byte call boundary
            ctx.emitter.instruction("call __rt_ob_flush_all");                  // drain buffered output before the fatal report
            ctx.emitter.instruction("mov rsp, r15");                            // restore the entry rsp once the flush returns
            abi::emit_symbol_address(ctx.emitter, "rsi", fatal_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", fatal_len as i64);
            ctx.emitter.instruction("mov edi, 1");                              // fd = stdout, where PHP writes this report
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the specific fatal message
            emit_uncaught_exit(ctx);
        }
    }
    ctx.emitter.label(&throw_label);
}

/// Writes an uncaught dynamic throwable diagnostic, or continues when a handler exists.
///
/// `class_name` names the PHP class in the fatal line (`Error`, `ValueError`, …); the message
/// itself is read from the 16-byte temporary the caller pushed, so this works for any throwable
/// whose text is only known at runtime.
fn emit_uncaught_dynamic_throwable_fatal_if_no_handler(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
) {
    let throw_label = ctx.next_label("dynamic_error_throw");
    let prefix = format!("\nFatal error: Uncaught {}: ", class_name);
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    let (suffix_label, suffix_len) = ctx.data.add_string(b"\n");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_handler_top", 0);
            ctx.emitter.instruction(&format!("cbnz x9, {}", throw_label));      // use the standard unwinder when a catch handler is active
            // Drain buffered output first: PHP emits it before the report, and this path used to
            // exit without flushing, discarding everything a program had buffered. `bl` leaves sp
            // untouched, so the message slots read below are unaffected.
            ctx.emitter.instruction("bl __rt_ob_flush_all");                    // drain buffered output before the fatal report
            ctx.emitter.instruction("mov x0, #1");                              // fd = stdout for the dynamic-error prefix
            abi::emit_symbol_address(ctx.emitter, "x1", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", prefix_len as i64);
            ctx.emitter.syscall(4);
            ctx.emitter.instruction("mov x0, #1");                              // fd = stdout for the runtime error message
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            ctx.emitter.syscall(4);
            ctx.emitter.instruction("mov x0, #1");                              // fd = stdout to terminate the diagnostic
            abi::emit_symbol_address(ctx.emitter, "x1", &suffix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", suffix_len as i64);
            ctx.emitter.syscall(4);
            emit_uncaught_exit(ctx);
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("test r10, r10");                           // check whether a catch handler is active
            ctx.emitter.instruction(&format!("jnz {}", throw_label));           // use the standard unwinder when a handler can receive the error
            // See the ARM64 path. rsp is SAVED and restored rather than simply aligned: the
            // dynamic form reads its message from temporary stack slots, which `and rsp, -16`
            // alone would move out from under it. r15 is callee-saved and the flush helper
            // touches no callee-saved register.
            ctx.emitter.instruction("mov r15, rsp");                            // stash the entry rsp in r15, which the flush helper preserves
            ctx.emitter.instruction("and rsp, -16");                            // realign the stack to the 16-byte call boundary
            ctx.emitter.instruction("call __rt_ob_flush_all");                  // drain buffered output before the fatal report
            ctx.emitter.instruction("mov rsp, r15");                            // restore the entry rsp so the message stack slots stay addressable
            abi::emit_symbol_address(ctx.emitter, "rsi", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", prefix_len as i64);
            ctx.emitter.instruction("mov edi, 1");                              // fd = stdout for the dynamic-error prefix
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the dynamic-error prefix
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", 8);
            ctx.emitter.instruction("mov edi, 1");                              // fd = stdout for the runtime error message
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the runtime error message
            abi::emit_symbol_address(ctx.emitter, "rsi", &suffix_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", suffix_len as i64);
            ctx.emitter.instruction("mov edi, 1");                              // fd = stdout to terminate the diagnostic
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the dynamic-error suffix
            emit_uncaught_exit(ctx);
        }
    }
    ctx.emitter.label(&throw_label);
}

/// Publishes any active exact profile before an uncaught generated error exits.
fn emit_uncaught_exit(ctx: &mut FunctionContext<'_>) {
    crate::codegen::frame::emit_instr_terminate(ctx);
    abi::emit_exit(ctx.emitter, UNCAUGHT_EXIT_STATUS);
}

/// Allocates a built-in throwable that owns the runtime message stored on the stack.
///
/// `class_id_symbol` selects the built-in class the object reports (`_spl_error_class_id`,
/// `_spl_value_error_class_id`, …). The message pointer/length come from the 16-byte temporary
/// the caller pushed, which is released once both words have been copied into the object.
fn emit_dynamic_throwable_object(ctx: &mut FunctionContext<'_>, class_id_symbol: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", 56); // compact Throwable: message/code/previous
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction("mov x9, #6");                              // heap kind 6 = throwable object instance
            ctx.emitter.instruction("str x9, [x0, #-8]");                       // stamp the allocation as a runtime object
            ctx.emitter.instruction("bl __rt_object_handle_acquire");           // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", class_id_symbol, 0);
            ctx.emitter.instruction("str x9, [x0]");                            // store the built-in throwable class id
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 0);
            ctx.emitter.instruction("str x9, [x0, #8]");                        // store the runtime exception message pointer
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 8);
            ctx.emitter.instruction("str x9, [x0, #16]");                       // store the runtime exception message length
            ctx.emitter.instruction("str xzr, [x0, #24]");                      // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "x0");
            ctx.emitter.instruction("str xzr, [x0, #40]");                      // previous defaults to null
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_store_reg_to_symbol(ctx.emitter, "x0", "_exc_value", 0);
            abi::emit_jump(ctx.emitter, "__rt_throw_current");
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rax", 56); // compact Throwable: message/code/previous
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 throwable heap kind
            ctx.emitter.instruction("mov QWORD PTR [rax - 8], r10");            // stamp the allocation as a runtime object
            ctx.emitter.instruction("call __rt_object_handle_acquire");         // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", class_id_symbol, 0);
            ctx.emitter.instruction("mov QWORD PTR [rax], r10");                // store the built-in throwable class id
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 0);
            ctx.emitter.instruction("mov QWORD PTR [rax + 8], r10");            // store the runtime exception message pointer
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 8);
            ctx.emitter.instruction("mov QWORD PTR [rax + 16], r10");           // store the runtime exception message length
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], 0");             // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "rax");
            ctx.emitter.instruction("mov QWORD PTR [rax + 40], 0");             // previous defaults to null
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_store_reg_to_symbol(ctx.emitter, "rax", "_exc_value", 0);
            abi::emit_jump(ctx.emitter, "__rt_throw_current");
        }
    }
}

/// Pushes a synthetic activation record so an `Error` raised by an internal method call shows
/// up in the uncaught trace as `#N <file>(<line>): Class->method(args...)`, the frame php prints
/// for a disabled internal method. The record links onto `_exc_call_frame_top` before the throw,
/// so `__rt_throw_current` snapshots it as frame #0; a caught throw unwinds and unlinks it again.
/// Call arguments are boxed into the record at push time and rendered by the frame reader with
/// the same compact formatter `debug_print_backtrace()` uses.
pub(in crate::codegen) fn emit_internal_method_trace_frame(
    ctx: &mut FunctionContext<'_>,
    class_name: Option<&str>,
    method_name: &str,
    args: &[ValueId],
    location: Option<(String, u32)>,
) -> Result<()> {
    let reader_label = ctx.next_label("internal_method_frame_reader");
    let done_label = ctx.next_label("internal_method_frame_done");
    let ret_label = ctx.next_label("internal_method_frame_ret");
    let line = location.as_ref().map_or(0, |(_, l)| *l) as i64;
    let file = location.as_ref().map(|(f, _)| f.clone()).unwrap_or_default();
    let (hash_label, hash_len) = ctx.data.add_string(b"#");
    let callee = match class_name {
        Some(class_name) => format!("{}->{}", class_name, method_name),
        None => method_name.to_string(),
    };
    let (prefix_label, prefix_len) =
        ctx.data.add_string(format!(" {}({}): {}(", file, line, callee).as_bytes());
    let (sep_label, sep_len) = ctx.data.add_string(b", ");
    let (suffix_label, suffix_len) = ctx.data.add_string(b")\n");
    let arg_count = args.len();
    let record_size = 40 + 8 * arg_count;
    let arg_types = args
        .iter()
        .map(|v| ctx.value_php_type(*v).map(|t| t.codegen_repr()))
        .collect::<Result<Vec<_>>>()?;
    match ctx.emitter.target.arch {
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rax", record_size as i64);
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction("push rax"); // keep the record pointer across argument boxing
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_call_frame_top", 0);
            ctx.emitter.instruction("mov QWORD PTR [rax], r10");
            abi::emit_load_int_immediate(ctx.emitter, "r10", 0);
            ctx.emitter.instruction("mov QWORD PTR [rax + 8], r10");
            abi::emit_load_int_immediate(ctx.emitter, "r10", 1);
            ctx.emitter.instruction("mov QWORD PTR [rax + 16], r10");
            abi::emit_symbol_address(ctx.emitter, "r10", &reader_label);
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], r10");
            abi::emit_load_int_immediate(ctx.emitter, "r10", line);
            ctx.emitter.instruction("mov QWORD PTR [rax + 32], r10");
            abi::emit_store_reg_to_symbol(ctx.emitter, "rax", "_exc_call_frame_top", 0);
            for (i, ty) in arg_types.iter().enumerate() {
                ctx.load_value_to_result(args[i])?;
                if !matches!(ty, crate::types::PhpType::Mixed | crate::types::PhpType::Union(_)) {
                    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, ty);
                }
                ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");
                ctx.emitter.instruction(&format!("mov QWORD PTR [r10 + {}], rax", 40 + 8 * i));
            }
            ctx.emitter.instruction("pop rax");
            abi::emit_jump(ctx.emitter, &done_label);
            ctx.emitter.label(&reader_label);
            // rdi = record, rsi = options, rdx = print index; print only in print mode.
            ctx.emitter.instruction("push rbp");
            ctx.emitter.instruction("mov rbp, rsp");
            ctx.emitter.instruction("push rdx");
            ctx.emitter.instruction("push rdi");
            ctx.emitter.instruction("cmp QWORD PTR [rbp - 8], 0");
            ctx.emitter.instruction(&format!("jl {}", ret_label));
            ctx.emitter.instruction("mov edi, 1");
            abi::emit_symbol_address(ctx.emitter, "rsi", &hash_label);
            ctx.emitter.instruction(&format!("mov edx, {}", hash_len));
            ctx.emitter.instruction("mov eax, 1");
            ctx.emitter.instruction("syscall");
            ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 8]");
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction("mov rsi, rax");
            ctx.emitter.instruction("mov edi, 1");
            ctx.emitter.instruction("mov eax, 1");
            ctx.emitter.instruction("syscall");
            abi::emit_symbol_address(ctx.emitter, "rsi", &prefix_label);
            ctx.emitter.instruction(&format!("mov edx, {}", prefix_len));
            ctx.emitter.instruction("mov edi, 1");
            ctx.emitter.instruction("mov eax, 1");
            ctx.emitter.instruction("syscall");
            for i in 0..arg_count {
                if i > 0 {
                    abi::emit_symbol_address(ctx.emitter, "rsi", &sep_label);
                    ctx.emitter.instruction(&format!("mov edx, {}", sep_len));
                    ctx.emitter.instruction("mov edi, 1");
                    ctx.emitter.instruction("mov eax, 1");
                    ctx.emitter.instruction("syscall");
                }
                ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 16]");
                ctx.emitter.instruction(&format!("mov rax, QWORD PTR [rax + {}]", 40 + 8 * i));
                abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
            }
            abi::emit_symbol_address(ctx.emitter, "rsi", &suffix_label);
            ctx.emitter.instruction(&format!("mov edx, {}", suffix_len));
            ctx.emitter.instruction("mov edi, 1");
            ctx.emitter.instruction("mov eax, 1");
            ctx.emitter.instruction("syscall");
            ctx.emitter.label(&ret_label);
            ctx.emitter.instruction("add rsp, 16");
            ctx.emitter.instruction("pop rbp");
            ctx.emitter.instruction("ret");
            ctx.emitter.label(&done_label);
        }
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", record_size as i64);
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction("str x0, [sp, #-16]!"); // keep the record pointer across argument boxing
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_call_frame_top", 0);
            ctx.emitter.instruction("str x9, [x0]");
            ctx.emitter.instruction("str xzr, [x0, #8]");
            ctx.emitter.instruction("mov x9, #1");
            ctx.emitter.instruction("str x9, [x0, #16]");
            abi::emit_symbol_address(ctx.emitter, "x9", &reader_label);
            ctx.emitter.instruction("str x9, [x0, #24]");
            abi::emit_load_int_immediate(ctx.emitter, "x9", line);
            ctx.emitter.instruction("str x9, [x0, #32]");
            abi::emit_store_reg_to_symbol(ctx.emitter, "x0", "_exc_call_frame_top", 0);
            for (i, ty) in arg_types.iter().enumerate() {
                ctx.load_value_to_result(args[i])?;
                if !matches!(ty, crate::types::PhpType::Mixed | crate::types::PhpType::Union(_)) {
                    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, ty);
                }
                ctx.emitter.instruction("ldr x9, [sp]");
                ctx.emitter.instruction(&format!("str x0, [x9, #{}]", 40 + 8 * i));
            }
            ctx.emitter.instruction("add sp, sp, #16");
            abi::emit_jump(ctx.emitter, &done_label);
            ctx.emitter.label(&reader_label);
            ctx.emitter.instruction("stp x29, x30, [sp, #-64]!");
            ctx.emitter.instruction("mov x29, sp");
            ctx.emitter.instruction("str x2, [sp, #16]");
            ctx.emitter.instruction("str x0, [sp, #24]");
            ctx.emitter.instruction("cmp x2, #0");
            ctx.emitter.instruction("b.lt 1f");
            ctx.emitter.instruction("mov x0, #1");
            abi::emit_symbol_address(ctx.emitter, "x1", &hash_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", hash_len));
            ctx.emitter.syscall(4);
            ctx.emitter.instruction("ldr x0, [sp, #16]");
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction("mov x0, #1");
            ctx.emitter.syscall(4);
            abi::emit_symbol_address(ctx.emitter, "x1", &prefix_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", prefix_len));
            ctx.emitter.instruction("mov x0, #1");
            ctx.emitter.syscall(4);
            for i in 0..arg_count {
                if i > 0 {
                    abi::emit_symbol_address(ctx.emitter, "x1", &sep_label);
                    ctx.emitter.instruction(&format!("mov x2, #{}", sep_len));
                    ctx.emitter.instruction("mov x0, #1");
                    ctx.emitter.syscall(4);
                }
                ctx.emitter.instruction("ldr x9, [sp, #24]");
                ctx.emitter.instruction(&format!("ldr x0, [x9, #{}]", 40 + 8 * i));
                abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
            }
            abi::emit_symbol_address(ctx.emitter, "x1", &suffix_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", suffix_len));
            ctx.emitter.instruction("mov x0, #1");
            ctx.emitter.syscall(4);
            ctx.emitter.instruction("1:");
            ctx.emitter.instruction("ldp x29, x30, [sp], #64");
            ctx.emitter.instruction("ret");
            ctx.emitter.label(&done_label);
        }
    }
    Ok(())
}

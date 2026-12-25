//! Purpose:
//! Lowers simple PCRE-style regex builtins for the EIR backend.
//! Bridges already-evaluated EIR operands to the shared target-aware regex runtime helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - `preg_match()` captures support both a direct local `$matches` variable and a
//!   by-reference parameter cell (`?array &$matches`), the latter written through the cell
//!   into the caller's storage exactly like a user-defined `&$param` writeback.
//! - `preg_replace_callback()` supports static string callbacks and descriptor-backed
//!   callable values through a regex-specific callback wrapper.
//! - `preg_split()` forces boxed Mixed element slots so dynamic flags cannot mismatch layout.

use crate::codegen::platform::Arch;
use crate::codegen::{abi, callable_descriptor};
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::DeferredCallbackWrapper;
use crate::codegen_support::emit_box_current_value_as_mixed;
use crate::ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use crate::names::function_symbol;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::callables;

const PREG_SPLIT_FORCE_MIXED_RESULT: i64 = 1 << 30;
const PREG_MATCH_RAW_PAIRS: i64 = 1 << 30;

/// Lowers `preg_match(pattern, subject, &matches?, flags?, offset?)` via the regex runtime.
///
/// The optional `$matches` out-parameter is populated through
/// `__rt_preg_match_capture`, including `PREG_OFFSET_CAPTURE` pairs and
/// `PREG_UNMATCHED_AS_NULL` values. The optional start offset uses the same
/// REG_STARTEND window for capture and count-only calls.
pub(crate) fn lower_preg_match(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_match", 2, 5)?;
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let matches_target = inst
        .operands
        .get(2)
        .copied()
        .map(|value| matches_target(ctx, value))
        .transpose()?;
    let flags = inst.operands.get(3).copied();
    let offset = inst.operands.get(4).copied();
    load_pattern_and_subject(ctx, pattern, subject)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => load_offset_arg(ctx, offset, "x6")?,
        Arch::X86_64 => load_offset_arg(ctx, offset, "r9")?,
    }
    if let Some(target) = &matches_target {
        // The capture helper builds an associative hash (so `$m['name']` reads work)
        // only when the destination is a boxed-Mixed cell and the pattern actually has
        // named groups. Signal that permission through the flag register so plain indexed
        // `$matches` locals keep their fast contiguous layout.
        let allow_hash = target_allows_named_hash(ctx, target)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                load_flags_arg(ctx, flags, "x7")?;
                if !allow_hash {
                    ctx.emitter.instruction(&format!("orr x7, x7, #{}", PREG_MATCH_RAW_PAIRS)); // raw indexed destinations store pair pointers directly
                }
            }
            Arch::X86_64 => {
                load_flags_arg(ctx, flags, "r10")?;
                if !allow_hash {
                    ctx.emitter.instruction(&format!("or r10, {}", PREG_MATCH_RAW_PAIRS)); // raw indexed destinations store pair pointers directly
                }
            }
        }
        let flag_reg = match ctx.emitter.target.arch {
            Arch::AArch64 => "x5",
            Arch::X86_64 => "r8",
        };
        abi::emit_load_int_immediate(ctx.emitter, flag_reg, allow_hash as i64);
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_capture");
        store_matches_array(ctx, target)?;
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match");
    }
    super::store_if_result(ctx, inst)
}

/// Lowers `mb_ereg_match(pattern, subject, options = null)` as a start-anchored regex match.
///
/// The bare delimiter-less pattern and subject use the shared regex string loader. Optional
/// options are passed as a string pair when present, or as `(0, 0)` for `null`/omitted options.
pub(crate) fn lower_mb_ereg_match(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "mb_ereg_match", 2, 3)?;
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let options = inst.operands.get(2).copied();
    load_mb_ereg_match_args(ctx, pattern, subject, options)?;
    abi::emit_call_label(ctx.emitter, "__rt_mb_ereg_match");
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_match_all(pattern, subject, &matches?, flags?, offset?)` through `__rt_preg_match_all_capture`.
///
/// The helper builds the full php-src capture matrix in `$matches` (PATTERN_ORDER/SET_ORDER,
/// OFFSET_CAPTURE pairs, UNMATCHED_AS_NULL) and honors the start offset. Count-only calls set an
/// internal flag bit so the helper skips matrix construction and just returns the match count.
pub(crate) fn lower_preg_match_all(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_match_all", 2, 5)?;
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let matches_target = inst
        .operands
        .get(2)
        .copied()
        .map(|value| matches_target(ctx, value))
        .transpose()?;
    let flags = inst.operands.get(3).copied();
    let offset = inst.operands.get(4).copied();
    load_pattern_and_subject(ctx, pattern, subject)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_flags_arg(ctx, flags, "x5")?;
            load_offset_arg(ctx, offset, "x6")?;
            if matches_target.is_none() {
                ctx.emitter.instruction("mov x7, #1");                          // set the no-capture flag bit
                ctx.emitter.instruction("lsl x7, x7, #29");                     // shift the flag into position
                ctx.emitter.instruction("orr x5, x5, x7");                      // merge the flag into the flags word
            }
        }
        Arch::X86_64 => {
            load_flags_arg(ctx, flags, "r8")?;
            load_offset_arg(ctx, offset, "r9")?;
            if matches_target.is_none() {
                ctx.emitter.instruction("or r8, 0x20000000");                   // set the no-capture flag bit
            }
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_match_all_capture");
    if let Some(target) = &matches_target {
        store_matches_array(ctx, target)?;
    }
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_quote(str, delimiter = null)` through the pure-string `__rt_preg_quote` helper.
///
/// The optional delimiter is passed as a string pair, or `(0, 0)` when absent or null,
/// matching php-src (a null/empty delimiter contributes the NUL char, which the
/// helper already escapes as `\000`).
pub(crate) fn lower_preg_quote(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_quote", 1, 2)?;
    let str_arg = super::expect_operand(inst, 0)?;
    let delim = inst.operands.get(1).copied();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, str_arg, "x1", "x2", "preg_quote str")?;
            load_optional_string_arg(ctx, delim, "x3", "x4", "preg_quote delimiter")?;
        }
        Arch::X86_64 => {
            load_string_arg(ctx, str_arg, "rdi", "rsi", "preg_quote str")?;
            load_optional_string_arg(ctx, delim, "rdx", "rcx", "preg_quote delimiter")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_quote");
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_grep(pattern, array, flags?)` through `__rt_preg_grep_mixed`.
pub(crate) fn lower_preg_grep(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_preg_grep_like(ctx, inst, "preg_grep", "__rt_preg_grep_mixed")
}

/// Lowers `preg_filter(pattern, array, flags?)` through `__rt_preg_filter_mixed`.
pub(crate) fn lower_preg_filter(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_preg_grep_like(ctx, inst, "preg_filter", "__rt_preg_filter_mixed")
}

/// Shared lowering for `preg_grep`/`preg_filter`: the array is boxed as a Mixed cell so
/// the runtime helper can dispatch on its concrete representation, and a compile failure
/// surfaces as `false` exactly like php-src.
fn lower_preg_grep_like(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    helper: &str,
) -> Result<()> {
    super::ensure_arg_count_between(inst, name, 2, 3)?;
    let pattern = super::expect_operand(inst, 0)?;
    let array = super::expect_operand(inst, 1)?;
    let flags = inst.operands.get(2).copied();
    let array_ty = ctx.value_php_type(array)?.codegen_repr();
    match array_ty {
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_) => {}
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} requires an array-compatible representation, got {:?}",
                name, other
            )));
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_result(array)?;
            emit_box_current_value_as_mixed(ctx.emitter, &array_ty);
            ctx.emitter.instruction("mov x3, x0");                              // move the boxed array to the subject slot
            load_string_arg(ctx, pattern, "x1", "x2", &format!("{name} pattern"))?;
            match flags {
                Some(flags) => {
                    require_integer_like(ctx.load_value_to_reg(flags, "x4")?, &format!("{name} flags"))?;
                }
                None => abi::emit_load_int_immediate(ctx.emitter, "x4", 0),
            }
        }
        Arch::X86_64 => {
            ctx.load_value_to_result(array)?;
            emit_box_current_value_as_mixed(ctx.emitter, &array_ty);
            ctx.emitter.instruction("mov rdx, rax");                            // move the boxed array to the subject slot
            load_string_arg(ctx, pattern, "rdi", "rsi", &format!("{name} pattern"))?;
            match flags {
                Some(flags) => {
                    require_integer_like(ctx.load_value_to_reg(flags, "rcx")?, &format!("{name} flags"))?;
                }
                None => abi::emit_load_int_immediate(ctx.emitter, "rcx", 0),
            }
        }
    }
    abi::emit_call_label(ctx.emitter, helper);
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_replace(pattern, replacement, subject, limit?, &count?)`.
///
/// The optional `$count` out-parameter is populated with the number of
/// replacements performed, computed via `__rt_preg_match_all` over the same
/// pattern/subject before the replacement runs (the unlimited `limit = -1` case,
/// which matches every supported call). The optional `$limit` argument is
/// caps the number of replacements (php-src: -1 = unlimited); `$count` is clamped to it.
pub(crate) fn lower_preg_replace(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_replace", 3, 5)?;
    let pattern = super::expect_operand(inst, 0)?;
    let replacement = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    let limit = inst.operands.get(3).copied();
    if let Some(count_value) = inst.operands.get(4).copied() {
        store_replacement_count_for_call(ctx, pattern, subject, limit, count_value)?;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, pattern, "x1", "x2", "preg_replace pattern")?;
            load_string_arg(ctx, replacement, "x3", "x4", "preg_replace replacement")?;
            load_string_arg(ctx, subject, "x5", "x6", "preg_replace subject")?;
            load_limit_arg(ctx, limit, "x7")?;
        }
        Arch::X86_64 => {
            load_string_arg(ctx, pattern, "rdi", "rsi", "preg_replace pattern")?;
            load_string_arg(ctx, replacement, "rdx", "rcx", "preg_replace replacement")?;
            load_string_arg(ctx, subject, "r8", "r9", "preg_replace subject")?;
            load_limit_arg(ctx, limit, "r10")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace");
    super::store_if_result(ctx, inst)
}

fn store_replacement_count_for_call(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
    limit: Option<ValueId>,
    count_value: ValueId,
) -> Result<()> {
    let count_target = matches_target(ctx, count_value)?;
    load_pattern_and_subject(ctx, pattern, subject)?;
    abi::emit_call_label(ctx.emitter, "__rt_preg_match_all");
    if let Some(limit) = limit {
        let int_reg = abi::int_result_reg(ctx.emitter).to_string();
        abi::emit_reserve_temporary_stack(ctx.emitter, 16);
        abi::emit_store_to_sp(ctx.emitter, &int_reg, 0);
        load_integer_option_to_result(ctx, Some(limit), -1, "preg_replace limit")?;
        abi::emit_store_to_sp(ctx.emitter, &int_reg, 8);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_load_temporary_stack_slot(ctx.emitter, &int_reg, 0);
                abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 8);
                ctx.emitter.instruction("cmp x9, #0");                          // check whether the limit is finite
                ctx.emitter.instruction("b.lt 1f");                             // keep negative limits unlimited
                ctx.emitter.instruction("cmp x0, x9");                          // compare the match count with the limit
                ctx.emitter.instruction("b.le 1f");                             // keep the count when it is within the limit
                ctx.emitter.instruction("mov x0, x9");                          // clamp the count to the limit
                ctx.emitter.label("1");
            }
            Arch::X86_64 => {
                abi::emit_load_temporary_stack_slot(ctx.emitter, &int_reg, 0);
                abi::emit_load_temporary_stack_slot(ctx.emitter, "rcx", 8);
                ctx.emitter.instruction("test rcx, rcx");                       // check whether the limit is finite
                ctx.emitter.instruction("js 1f");                               // keep negative limits unlimited
                ctx.emitter.instruction("cmp rax, rcx");                        // compare the match count with the limit
                ctx.emitter.instruction("jle 1f");                              // keep the count when it is within the limit
                ctx.emitter.instruction("mov rax, rcx");                        // clamp the count to the limit
                ctx.emitter.label("1");
            }
        }
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    store_replacement_count(ctx, &count_target)
}

/// Lowers `preg_replace_callback(pattern, callback, subject)` through supported direct callbacks.
pub(crate) fn lower_preg_replace_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_replace_callback", 3, 6)?;
    let pattern = super::expect_operand(inst, 0)?;
    let callback = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    let limit = inst.operands.get(3).copied();
    let flags = inst.operands.get(5).copied();
    let count_target = inst
        .operands
        .get(4)
        .copied()
        .map(|value| matches_target(ctx, value))
        .transpose()?;
    if let Some(target) = count_target.as_ref() {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        store_replacement_count(ctx, target)?;
    }
    let mixed_matches = callback_flags_may_mix(ctx, flags)?;
    let matches_type = if mixed_matches {
        PhpType::Array(Box::new(PhpType::Mixed))
    } else {
        preg_matches_type()
    };
    let callback_target = preg_replace_callback_target(ctx, callback, mixed_matches, matches_type)?;
    let env_bytes = callback_target.reserve_env(ctx)?;
    let int_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    load_integer_option_to_result(ctx, limit, -1, "preg_replace_callback limit")?;
    abi::emit_store_to_sp(ctx.emitter, &int_reg, 0);
    load_integer_option_to_result(ctx, flags, 0, "preg_replace_callback flags")?;
    abi::emit_store_to_sp(ctx.emitter, &int_reg, 8);
    emit_preg_replace_callback_count_arg(ctx, count_target.as_ref())?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, pattern, "x1", "x2", "preg_replace_callback pattern")?;
            abi::emit_symbol_address(ctx.emitter, "x3", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "x4", env_bytes, 32);
            load_string_arg(ctx, subject, "x5", "x6", "preg_replace_callback subject")?;
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x8", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 24);
            abi::emit_load_int_immediate(ctx.emitter, "x7", callback_target.matches_mode as i64);
        }
        Arch::X86_64 => {
            load_string_arg(ctx, pattern, "rdi", "rsi", "preg_replace_callback pattern")?;
            abi::emit_symbol_address(ctx.emitter, "rdx", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "rcx", env_bytes, 32);
            load_string_arg(ctx, subject, "r8", "r9", "preg_replace_callback subject")?;
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", 16);
            abi::emit_load_int_immediate(ctx.emitter, "r10", callback_target.matches_mode as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 24);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace_callback");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    callback_target.release_env(ctx, env_bytes);
    super::store_if_result(ctx, inst)
}

fn emit_preg_replace_callback_count_arg(
    ctx: &mut FunctionContext<'_>,
    target: Option<&MatchesTarget>,
) -> Result<()> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let destination_reg = abi::int_result_reg(ctx.emitter).to_string();
    let mode_reg = abi::symbol_scratch_reg(ctx.emitter).to_string();
    let Some(target) = target else {
        abi::emit_load_int_immediate(ctx.emitter, &destination_reg, 0);
        abi::emit_store_to_sp(ctx.emitter, &destination_reg, 0);
        abi::emit_store_to_sp(ctx.emitter, &destination_reg, 8);
        return Ok(());
    };
    let mixed = match target {
        MatchesTarget::Local(slot) => {
            let offset = ctx.local_offset(*slot)?;
            let local_repr = ctx.local_php_type(*slot)?.codegen_repr();
            let mixed = matches!(local_repr, PhpType::Mixed | PhpType::Union(_));
            if mixed {
                abi::load_at_offset(ctx.emitter, &destination_reg, offset);
            } else {
                abi::emit_frame_slot_address(ctx.emitter, &destination_reg, offset);
            }
            mixed
        }
        MatchesTarget::RefCell { slot, cell_ty } => {
            let offset = ctx.local_offset(*slot)?;
            let cell_repr = cell_ty.codegen_repr();
            let mixed = matches!(cell_repr, PhpType::Mixed | PhpType::Union(_));
            abi::load_at_offset(ctx.emitter, &destination_reg, offset);
            if mixed {
                abi::emit_load_from_address(ctx.emitter, &destination_reg, &destination_reg, 0);
            }
            mixed
        }
    };
    abi::emit_store_to_sp(ctx.emitter, &destination_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, &mode_reg, i64::from(mixed));
    abi::emit_store_to_sp(ctx.emitter, &mode_reg, 8);
    Ok(())
}

#[derive(Clone, Copy)]
#[repr(i64)]
enum PregMatchesMode {
    RawStrings = 0,
    RawMixed = 1,
    BoxedStrings = 2,
    BoxedMixed = 3,
}

/// Runtime callback target passed to `__rt_preg_replace_callback`.
struct PregReplaceCallbackTarget {
    entry_label: String,
    env: PregReplaceCallbackEnv,
    matches_mode: PregMatchesMode,
}

impl PregReplaceCallbackTarget {
    /// Reserves any callback environment required by the regex callback runtime.
    fn reserve_env(&self, ctx: &mut FunctionContext<'_>) -> Result<usize> {
        self.env.reserve(ctx)
    }

    /// Releases any reserved callback environment while preserving the regex result.
    fn release_env(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize) {
        self.env.release(ctx, env_bytes);
    }
}

/// Descriptor environment source used by the regex callback wrapper.
enum PregReplaceCallbackEnv {
    None,
    Descriptor(ValueId),
    RuntimeString(ValueId),
    CallableArray {
        callable: ValueId,
        instance_only: bool,
    },
}

impl PregReplaceCallbackEnv {
    /// Reserves the stack environment expected by the deferred regex callback wrapper.
    fn reserve(&self, ctx: &mut FunctionContext<'_>) -> Result<usize> {
        match self {
            Self::None => Ok(0),
            Self::Descriptor(callback) => reserve_descriptor_callback_env(ctx, *callback),
            Self::RuntimeString(callback) => {
                reserve_runtime_string_descriptor_callback_env(ctx, *callback)
            }
            Self::CallableArray {
                callable,
                instance_only,
                ..
            } => reserve_callable_array_descriptor_callback_env(ctx, *callable, *instance_only),
        }
    }

    /// Releases a descriptor environment only when this target owns the descriptor.
    fn release(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize) {
        if env_bytes == 0 {
            return;
        }
        if self.releases_descriptor() {
            release_descriptor_callback_env_preserving_result(ctx, env_bytes);
        } else {
            abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
        }
    }

    /// Returns true when the environment owns a descriptor pointer that must be released.
    fn releases_descriptor(&self) -> bool {
        matches!(self, Self::RuntimeString(_) | Self::CallableArray { .. })
    }
}

/// Resolves a regex replacement callback to a runtime callback entry and optional environment.
fn preg_replace_callback_target(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
    mixed_matches: bool,
    matches_type: PhpType,
) -> Result<PregReplaceCallbackTarget> {
    if let Some((entry_label, boxed_matches)) = static_string_callback_entry(ctx, callback)? {
        return Ok(PregReplaceCallbackTarget {
            entry_label,
            env: PregReplaceCallbackEnv::None,
            matches_mode: preg_matches_mode(boxed_matches, mixed_matches),
        });
    }
    let callback_ty = ctx.raw_value_php_type(callback)?;
    let callback_codegen_ty = callback_ty.codegen_repr();
    let matches_mode = preg_matches_mode(false, mixed_matches);
    match callback_codegen_ty {
        PhpType::Str => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx, matches_type),
                env: PregReplaceCallbackEnv::RuntimeString(callback),
                matches_mode,
            });
        }
        PhpType::Callable => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx, matches_type),
                env: PregReplaceCallbackEnv::Descriptor(callback),
                matches_mode,
            });
        }
        PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx, matches_type),
                env: PregReplaceCallbackEnv::CallableArray {
                    callable: callback,
                    instance_only: true,
                },
                matches_mode,
            });
        }
        PhpType::Array(elem) if elem.codegen_repr() == PhpType::Str => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx, matches_type),
                env: PregReplaceCallbackEnv::CallableArray {
                    callable: callback,
                    instance_only: false,
                },
                matches_mode,
            });
        }
        _ => {}
    }
    let value_ref = ctx
        .function
        .value(callback)
        .ok_or_else(|| CodegenIrError::missing_entry("value", callback.as_raw()))?;
    let source_op = value_source_instruction(ctx, callback)?
        .map(|inst| format!("{:?}", inst.op))
        .unwrap_or_else(|| "non-instruction".to_string());
    Err(CodegenIrError::unsupported(format!(
        "preg_replace_callback callback with unsupported EIR type {:?} (raw {:?}, ir {:?}, source {})",
        ctx.value_php_type(callback)?,
        callback_ty,
        value_ref.ir_type,
        source_op
    )))
}

fn preg_matches_mode(boxed: bool, mixed: bool) -> PregMatchesMode {
    match (boxed, mixed) {
        (false, false) => PregMatchesMode::RawStrings,
        (false, true) => PregMatchesMode::RawMixed,
        (true, false) => PregMatchesMode::BoxedStrings,
        (true, true) => PregMatchesMode::BoxedMixed,
    }
}

/// Resolves a literal string callback to a module-local function entry.
fn static_string_callback_entry(
    ctx: &FunctionContext<'_>,
    callback: ValueId,
) -> Result<Option<(String, bool)>> {
    let Some(callback_name) = maybe_const_string_operand(ctx, callback)? else {
        return Ok(None);
    };
    let Some(function) = ctx.callable_function_by_name(&callback_name) else {
        return Ok(None);
    };
    let box_matches = function.params.first().is_some_and(|param| {
        param.php_type.codegen_repr() == PhpType::Mixed
    });
    Ok(Some((function_symbol(&function.name), box_matches)))
}

/// Emits a descriptor callback wrapper that adapts regex matches to callable descriptors.
fn emit_descriptor_callback_wrapper(
    ctx: &mut FunctionContext<'_>,
    matches_type: PhpType,
) -> String {
    let wrapper_label = ctx.next_label("preg_replace_descriptor_callback_wrapper");
    let done_label = ctx.next_label("preg_replace_descriptor_callback_after_wrapper");
    let wrapper = DeferredCallbackWrapper {
        label: wrapper_label.clone(),
        visible_arg_types: vec![matches_type],
        target_visible_arg_types: None,
        capture_types: Vec::new(),
        descriptor_prefix_types: Vec::new(),
        descriptor_return_type: Some(PhpType::Str),
        invocation_scope_class_id: ctx.callable_callback_scope(),
    };
    abi::emit_jump(ctx.emitter, &done_label);
    crate::codegen::emit_callback_wrapper(ctx.emitter, &wrapper);
    ctx.emitter.label(&done_label);
    wrapper_label
}

/// Reserves a one-slot callback environment containing the callable descriptor.
fn reserve_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let callback_ty = ctx.load_value_to_result(callback)?;
    if callback_ty.codegen_repr() != PhpType::Callable {
        return Err(CodegenIrError::invalid_module(format!(
            "preg_replace_callback descriptor operand has PHP type {:?}",
            callback_ty
        )));
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x0, [sp]");                            // store the runtime callable descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // store the runtime callable descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Reserves a one-slot callback environment containing a runtime string descriptor.
fn reserve_runtime_string_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let descriptor_reg = abi::int_result_reg(ctx.emitter).to_string();
    callables::emit_runtime_string_descriptor_value(
        ctx,
        callable,
        &descriptor_reg,
        "preg_replace_callback",
        false,
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {descriptor_reg}, [sp]")); // store the runtime string descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {descriptor_reg}"));
            // store the runtime string descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Reserves a one-slot callback environment containing a callable-array descriptor.
fn reserve_callable_array_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    instance_only: bool,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    if instance_only {
        callables::emit_runtime_mixed_instance_callable_array_descriptor_value(
            ctx,
            callable,
            "preg_replace_callback",
        )?;
    } else {
        callables::emit_runtime_callable_array_descriptor_value(
            ctx,
            callable,
            "preg_replace_callback",
        )?;
    }
    let descriptor_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {descriptor_reg}, [sp]")); // store the callable-array descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {descriptor_reg}"));
            // store the callable-array descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Releases an owned descriptor env while preserving the regex replacement string result.
fn release_descriptor_callback_env_preserving_result(
    ctx: &mut FunctionContext<'_>,
    env_bytes: usize,
) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 16);
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
}

/// Loads the optional callback environment argument expected by the regex runtime.
fn load_static_callback_env_arg(
    ctx: &mut FunctionContext<'_>,
    env_reg: &str,
    env_bytes: usize,
    extra_stack_offset: usize,
) {
    if env_bytes == 0 {
        abi::emit_load_int_immediate(ctx.emitter, env_reg, 0);
    } else {
        abi::emit_temporary_stack_address(ctx.emitter, env_reg, extra_stack_offset);
    }
}

/// Returns the matches array type passed to preg replacement callbacks.
fn preg_matches_type() -> PhpType {
    PhpType::Array(Box::new(PhpType::Str))
}

/// Lowers `preg_split(pattern, subject, limit?, flags?)` through the regex split helper.
pub(crate) fn lower_preg_split(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_split", 2, 4)?;
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let limit = inst.operands.get(2).copied();
    let flags = inst.operands.get(3).copied();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, pattern, "x1", "x2", "preg_split pattern")?;
            load_string_arg(ctx, subject, "x3", "x4", "preg_split subject")?;
            load_limit_arg(ctx, limit, "x5")?;
            load_flags_arg(ctx, flags, "x6")?;
            ctx.emitter
                .instruction(&format!("orr x6, x6, #{}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
        Arch::X86_64 => {
            load_string_arg(ctx, pattern, "rdi", "rsi", "preg_split pattern")?;
            load_string_arg(ctx, subject, "rdx", "rcx", "preg_split subject")?;
            load_limit_arg(ctx, limit, "r8")?;
            load_flags_arg(ctx, flags, "r9")?;
            ctx.emitter
                .instruction(&format!("or r9, {}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_split");
    super::store_if_result(ctx, inst)
}

/// Loads pattern and subject string operands into the regex runtime ABI registers.
pub(super) fn load_pattern_and_subject(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, pattern, "x1", "x2", "preg pattern")?;
            load_string_arg(ctx, subject, "x3", "x4", "preg subject")
        }
        Arch::X86_64 => {
            load_string_arg(ctx, pattern, "rdi", "rsi", "preg pattern")?;
            load_string_arg(ctx, subject, "rdx", "rcx", "preg subject")
        }
    }
}

/// Loads `mb_ereg_match()` pattern, subject, and optional options into runtime ABI registers.
fn load_mb_ereg_match_args(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
    options: Option<ValueId>,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_arg(ctx, pattern, "x1", "x2", "mb_ereg_match pattern")?;
            load_string_arg(ctx, subject, "x3", "x4", "mb_ereg_match subject")?;
            load_optional_string_arg(ctx, options, "x5", "x6", "mb_ereg_match options")
        }
        Arch::X86_64 => {
            load_string_arg(ctx, pattern, "rdi", "rsi", "mb_ereg_match pattern")?;
            load_string_arg(ctx, subject, "rdx", "rcx", "mb_ereg_match subject")?;
            load_optional_string_arg(ctx, options, "r8", "r9", "mb_ereg_match options")
        }
    }
}

/// Storage destination for a `preg_*` out-parameter such as `$matches` or `$count`.
///
/// `Local` writes the captured value straight into a plain local frame slot (the historical
/// path). `RefCell` writes it through a by-reference parameter cell into the caller's storage,
/// mirroring the writeback that user-defined `&$param` arguments perform.
enum MatchesTarget {
    /// A plain local slot holding the captured value directly.
    Local(LocalSlotId),
    /// A by-reference parameter slot holding a pointer to the caller's storage, plus the
    /// declared type of the value the cell points to.
    RefCell { slot: LocalSlotId, cell_ty: PhpType },
}

/// Resolves a `preg_*` out-parameter operand (`$matches`/`$count`) to its storage destination.
///
/// Accepts a plain `load_local` (a direct local slot) or a `load_ref_cell` / promoted ref-cell
/// local (a by-reference parameter). For the by-reference case it records the cell's declared
/// type so the value can be coerced and written through the cell into the caller's storage.
fn matches_target(ctx: &FunctionContext<'_>, value: ValueId) -> Result<MatchesTarget> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(
            "preg_match matches argument that is not a local load",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if !matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell) {
        return Err(CodegenIrError::unsupported(
            "preg_match matches argument that is not a local variable",
        ));
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "preg_match matches load missing local slot",
        ));
    };
    if inst_ref.op == Op::LoadRefCell || ctx.local_stores_ref_cell_pointer(slot) {
        let cell_ty = ctx.local_php_type(slot)?;
        Ok(MatchesTarget::RefCell { slot, cell_ty })
    } else {
        Ok(MatchesTarget::Local(slot))
    }
}

/// Returns whether a `$matches` destination uses boxed Mixed storage and may receive a hash.
fn target_allows_named_hash(
    ctx: &FunctionContext<'_>,
    target: &MatchesTarget,
) -> Result<bool> {
    Ok(match target {
        MatchesTarget::RefCell { cell_ty, .. } => {
            matches!(cell_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        }
        MatchesTarget::Local(slot) => matches!(
            ctx.local_php_type(*slot)?.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        ),
    })
}

/// Stores the `preg_replace()` replacement count (in the int result register) into its destination.
fn store_replacement_count(ctx: &mut FunctionContext<'_>, target: &MatchesTarget) -> Result<()> {
    match target {
        MatchesTarget::Local(slot) => {
            let offset = ctx.local_offset(*slot)?;
            let local_repr = ctx.local_php_type(*slot)?.codegen_repr();
            if matches!(local_repr, PhpType::Mixed | PhpType::Union(_)) {
                let int_reg = abi::int_result_reg(ctx.emitter);
                abi::emit_reserve_temporary_stack(ctx.emitter, 16);
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
                abi::emit_store_to_sp(ctx.emitter, int_reg, 0);
                abi::load_at_offset(ctx.emitter, int_reg, offset);
                abi::emit_decref_if_refcounted(ctx.emitter, &local_repr);
                abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 0);
                abi::store_at_offset(ctx.emitter, int_reg, offset);
                abi::emit_release_temporary_stack(ctx.emitter, 16);
            } else {
                abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
            }
            Ok(())
        }
        MatchesTarget::RefCell { slot, cell_ty } => {
            store_count_through_ref_cell(ctx, *slot, cell_ty)
        }
    }
}

/// Returns the local slot represented by a `preg_match_all()` `$matches` operand.
///
/// Named-argument lowering may materialize the default empty array when `$matches`
/// was omitted. Only that empty allocation is count-only; unsupported global,
/// static or other non-local storage must never silently discard capture output.
pub(super) fn optional_matches_local_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LocalSlotId>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(
            "preg_match_all(): non-local $matches destinations are not supported",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if !matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue) {
        if inst_ref.op == Op::ConstNull
            || (inst_ref.op == Op::ArrayNew
                && inst_ref.immediate == Some(Immediate::Capacity(0)))
        {
            return Ok(None);
        }
        return Err(CodegenIrError::unsupported(
            "preg_match_all(): non-local $matches destinations are not supported",
        ));
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "preg_match_all matches load missing local slot",
        ));
    };
    Ok(Some(slot))
}

/// Boxes the count returned by `preg_match`/`preg_match_all` as PHP `int|false`.
///
/// The runtime returns `-1` when compilation or flag validation fails, and when
/// `preg_match()` sees the removed `/e` modifier; that records `PREG_INTERNAL_ERROR`.
/// The call's own match error (backtrack limit, malformed UTF-8), folded into the count as
/// `MATCH_ERROR_COUNT` before `$matches` was written, also yields `false`; so does the
/// capture helper's out-of-range `$offset`, which returns that same `-2` after recording
/// `PREG_INTERNAL_ERROR` itself.
/// The EIR result is a union, so its representation is a Mixed cell and the raw
/// count must be boxed before storage.
pub(super) fn box_count_or_false(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let invalid_label = ctx.next_label("preg_count_invalid");
    let false_label = ctx.next_label("preg_count_false");
    let done_label = ctx.next_label("preg_count_done");
    let error_count = super::regex_errors::MATCH_ERROR_COUNT;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // compare the count against the failure sentinel
            ctx.emitter.instruction(&format!("b.eq {invalid_label}"));          // -1 is an invalid pattern
            ctx.emitter.instruction(&format!("cmn x0, #{}", -error_count));     // did the call's own match fail?
            ctx.emitter.instruction(&format!("b.eq {false_label}"));            // a match error boxes PHP false
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // compare the count against the failure sentinel
            ctx.emitter.instruction(&format!("je {invalid_label}"));            // -1 is an invalid pattern
            ctx.emitter.instruction(&format!("cmp rax, {error_count}"));        // did the call's own match fail?
            ctx.emitter.instruction(&format!("je {false_label}"));              // a match error boxes PHP false
        }
    }
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&invalid_label);
    super::regex_errors::emit_record_internal_error(ctx);
    ctx.emitter.label(&false_label);
    emit_box_false(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Boxes PHP `false` as the call's Mixed result.
fn emit_box_false(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #3");                              // runtime tag 3 = boolean
            ctx.emitter.instruction("mov x1, #0");                              // bool(false) payload
            ctx.emitter.instruction("mov x2, #0");                              // bool has no high payload word
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, 3");                              // runtime tag 3 = boolean
            ctx.emitter.instruction("xor edi, edi");                            // bool(false) payload
            ctx.emitter.instruction("xor esi, esi");                            // bool has no high payload word
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
}

/// Stores the capture array only when the regex call succeeded, releasing the failure array otherwise.
///
/// PHP leaves a caller-supplied `$matches` variable untouched when pattern compilation fails
/// or `preg_match()` sees the removed `/e` modifier. The runtime reports that path with a `-1`
/// count and a fresh empty array, so the lowering drops the array instead of writing it.
pub(super) fn store_matches_array_on_success(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    _raw_capture_type: &PhpType,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let failed = ctx.next_label("preg_matches_failed");
    let done = ctx.next_label("preg_matches_store_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // did pattern compilation return the -1 failure sentinel?
            ctx.emitter.instruction(&format!("b.eq {}", failed));               // leave the caller's matches variable untouched
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // did pattern compilation return the -1 failure sentinel?
            ctx.emitter.instruction(&format!("je {}", failed));                 // leave the caller's matches variable untouched
        }
    }
    store_matches_array(ctx, &MatchesTarget::Local(slot))?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&failed);
    abi::emit_push_reg(ctx.emitter, result);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the unused failure array to the release helper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdx");                            // pass the unused failure array to the release helper
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, result);
    ctx.emitter.label(&done);
    Ok(())
}

/// Stores the runtime-built matches array into its destination without clobbering the match flag.
fn store_matches_array(ctx: &mut FunctionContext<'_>, target: &MatchesTarget) -> Result<()> {
    match target {
        MatchesTarget::Local(slot) => store_matches_array_local(ctx, *slot),
        MatchesTarget::RefCell { slot, cell_ty } => {
            store_matches_array_through_ref_cell(ctx, *slot, cell_ty)
        }
    }
}

/// Stores the runtime-built matches array (ptr in x1/rdx) into a plain local slot.
fn store_matches_array_local(ctx: &mut FunctionContext<'_>, slot: LocalSlotId) -> Result<()> {
    let offset = ctx.local_offset(slot)?;
    let local_ty = ctx.local_php_type(slot)?.codegen_repr();
    if matches!(local_ty, PhpType::Mixed | PhpType::Union(_)) {
        let matches_reg = match ctx.emitter.target.arch {
            Arch::AArch64 => "x1",
            Arch::X86_64 => "rdx",
        };
        let int_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_reserve_temporary_stack(ctx.emitter, 32);                         // scratch frame: flag, owned array ptr, boxed value
        abi::emit_store_to_sp(ctx.emitter, int_reg, 0);                             // save the preg_match flag for the final result store
        abi::emit_store_to_sp(ctx.emitter, matches_reg, 8);                         // save the freshly owned matches array pointer
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 8);               // reload the owned array for kind-aware boxing
        abi::emit_call_label(ctx.emitter, "__rt_mixed_from_array_kind");            // box as indexed or hash from the runtime heap kind
        abi::emit_store_to_sp(ctx.emitter, int_reg, 16);                            // save the boxed Mixed cell across the original release
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 8);               // reload the original owned array pointer
        abi::emit_call_label(ctx.emitter, "__rt_decref_any");                       // drop the original reference retained by the Mixed cell
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 16);              // reload the boxed Mixed cell for the local store
        abi::store_at_offset(ctx.emitter, int_reg, offset);
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 0);               // restore the preg_match flag for `store_if_result`
        abi::emit_release_temporary_stack(ctx.emitter, 32);
        return Ok(());
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::store_at_offset(ctx.emitter, "x1", offset);
        }
        Arch::X86_64 => {
            abi::store_at_offset(ctx.emitter, "rdx", offset);
        }
    }
    Ok(())
}

/// Writes the runtime-built `$matches` array through a by-reference parameter cell.
///
/// Mirrors a user-defined `&$param` writeback: the previous value held in the caller's storage
/// is released first, then the freshly owned matches array (built by `__rt_preg_match_capture`,
/// ptr in x1/rdx) is written through the cell into the caller's variable. When the cell's
/// declared type is `Mixed`, the array is boxed into a mixed cell (which retains the array), so
/// the original array reference is released afterwards, leaving the cell the sole owner. The
/// match flag in the int result register is preserved across every helper call.
fn store_matches_array_through_ref_cell(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    cell_ty: &PhpType,
) -> Result<()> {
    let cell_repr = cell_ty.codegen_repr();
    if !matches!(cell_repr, PhpType::Array(_) | PhpType::Mixed | PhpType::Union(_)) {
        return Err(CodegenIrError::unsupported(format!(
            "preg_match $matches by-reference parameter of PHP type {:?}",
            cell_repr
        )));
    }
    let matches_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    };
    let int_reg = abi::int_result_reg(ctx.emitter);
    let offset = ctx.local_offset(slot)?;
    let boxes_to_mixed = matches!(cell_repr, PhpType::Mixed | PhpType::Union(_));

    // -- preserve the match flag and the owned matches array across the writeback helpers --
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);                         // scratch frame: flag, owned array ptr, store value
    abi::emit_store_to_sp(ctx.emitter, int_reg, 0);                             // save the preg_match flag for the final result store
    abi::emit_store_to_sp(ctx.emitter, matches_reg, 8);                         // save the freshly owned matches array pointer

    // -- release the previous value held in the caller's storage through the cell --
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, offset);                      // load the by-reference cell pointer into the caller's storage
    abi::emit_load_from_address(ctx.emitter, int_reg, pointer_reg, 0);          // load the previous value the caller's variable held
    abi::emit_decref_if_refcounted(ctx.emitter, &cell_repr);                    // release the previous value (the runtime helper ignores null/non-heap)

    // -- materialize the value to write through the cell from the owned matches array --
    abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 8);              // reload the owned matches array pointer into the value register
    if boxes_to_mixed {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_from_array_kind");       // box kind-aware (tag 4 indexed / 5 hash) so `$m['name']` reads work; retains the child
        abi::emit_store_to_sp(ctx.emitter, int_reg, 16);                       // save the boxed mixed-cell pointer to store through the cell
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 8);          // reload the original owned array pointer for release
        abi::emit_call_label(ctx.emitter, "__rt_decref_any");                 // drop the original array/hash reference kind-aware; the mixed cell now owns it
        abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 16);         // reload the boxed mixed-cell pointer to write through the cell
    }

    // -- write the new value through the cell into the caller's variable --
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, offset);                      // reload the by-reference cell pointer after the helper calls
    abi::emit_store_to_address(ctx.emitter, int_reg, pointer_reg, 0);           // write the matches value into the caller's storage

    // -- restore the match flag for the result store and release the scratch frame --
    abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 0);             // restore the preg_match flag for `store_if_result`
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
}

/// Writes the `preg_replace()` replacement count through a by-reference parameter cell.
///
/// The count is a plain integer in the int result register. When the cell stores an integer
/// (or bool) it is written directly; when the cell's declared type is `Mixed` the count is
/// boxed and the previous value released, mirroring `store_matches_array_through_ref_cell`.
/// Unlike the matches store there is no second live result to preserve at this point.
fn store_count_through_ref_cell(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    cell_ty: &PhpType,
) -> Result<()> {
    let cell_repr = cell_ty.codegen_repr();
    let int_reg = abi::int_result_reg(ctx.emitter);
    let offset = ctx.local_offset(slot)?;
    match cell_repr {
        PhpType::Int | PhpType::Bool => {
            let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, pointer_reg, offset);             // load the by-reference cell pointer into the caller's storage
            abi::emit_store_to_address(ctx.emitter, int_reg, pointer_reg, 0);  // write the replacement count into the caller's variable
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_reserve_temporary_stack(ctx.emitter, 16);                // scratch frame: boxed count value
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);      // box the integer count into a mixed cell
            abi::emit_store_to_sp(ctx.emitter, int_reg, 0);                   // save the boxed count to store after releasing the old value
            let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, pointer_reg, offset);            // load the by-reference cell pointer into the caller's storage
            abi::emit_load_from_address(ctx.emitter, int_reg, pointer_reg, 0); // load the previous value the caller's variable held
            abi::emit_decref_if_refcounted(ctx.emitter, &cell_repr);          // release the previous value (the runtime helper ignores null/non-heap)
            abi::emit_load_temporary_stack_slot(ctx.emitter, int_reg, 0);     // reload the boxed count pointer to write through the cell
            let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, pointer_reg, offset);            // reload the by-reference cell pointer after the helper calls
            abi::emit_store_to_address(ctx.emitter, int_reg, pointer_reg, 0); // write the boxed count into the caller's storage
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "preg_replace $count by-reference parameter of PHP type {:?}",
            other
        ))),
    }
}

fn callback_flags_may_mix(
    ctx: &FunctionContext<'_>,
    flags: Option<ValueId>,
) -> Result<bool> {
    let Some(flags) = flags else {
        return Ok(false);
    };
    let Some(inst) = value_source_instruction(ctx, flags)? else {
        return Ok(true);
    };
    match (inst.op, inst.immediate.as_ref()) {
        (Op::ConstI64, Some(Immediate::I64(value))) => Ok(*value & (256 | 512) != 0),
        (Op::ConstBool, Some(Immediate::Bool(_))) => Ok(false),
        _ => Ok(true),
    }
}

/// Returns a string literal value when `value` is defined by a `ConstStr` instruction.
fn maybe_const_string_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<Option<String>> {
    let Some(inst_ref) = value_source_instruction(ctx, value)? else {
        return Ok(None);
    };
    if inst_ref.op != Op::ConstStr {
        return Ok(None);
    }
    let Some(Immediate::Data(data)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "preg_replace_callback callback string literal has no data id",
        ));
    };
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .cloned()
        .map(Some)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))
}

/// Returns the instruction that defines an SSA value, when it has one.
fn value_source_instruction<'a>(
    ctx: &'a FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<&'a Instruction>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    ctx.function
        .instruction(inst)
        .map(Some)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))
}

/// Loads a string operand into an explicit pointer/length register pair.
fn load_string_arg(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    ptr_reg: &str,
    len_reg: &str,
    context: &str,
) -> Result<()> {
    let ty = ctx.value_php_type(value)?;
    if ty != PhpType::Str {
        // PHP coerces a regex string operand to string, but the EIR regex bridge
        // does not yet coerce a non-string (e.g. Mixed) operand. Emit a runtime
        // fatal rather than miscompiling. Runtime-dead for the YAML probe: the
        // only Mixed operand is the block-scalar `$modifiers` subject on a path
        // the probe's simple mapping never reaches.
        let message = format!(
            "Fatal error: {} with PHP type {} is not yet supported by the elephc EIR backend\n",
            context, ty
        );
        super::super::emit_unsupported_feature_fatal(ctx, &message);
        return Ok(());
    }
    ctx.load_string_value_to_regs(value, ptr_reg, len_reg)
}

/// Loads an optional string operand, using a null pointer and zero length when absent or null.
fn load_optional_string_arg(
    ctx: &mut FunctionContext<'_>,
    value: Option<ValueId>,
    ptr_reg: &str,
    len_reg: &str,
    context: &str,
) -> Result<()> {
    let Some(value) = value else {
        abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
        abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
        return Ok(());
    };
    let ty = ctx.value_php_type(value)?;
    if matches!(ty, PhpType::Void | PhpType::Never) {
        abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
        abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
        return Ok(());
    }
    require_string(ty, context)?;
    ctx.load_string_value_to_regs(value, ptr_reg, len_reg)
}

fn load_integer_option_to_result(
    ctx: &mut FunctionContext<'_>,
    value: Option<ValueId>,
    default: i64,
    context: &str,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    let Some(value) = value else {
        abi::emit_load_int_immediate(ctx.emitter, &result_reg, default);
        return Ok(());
    };
    let ty = ctx.load_value_to_reg(value, &result_reg)?;
    match ty {
        PhpType::Int | PhpType::Bool => Ok(()),
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            context, other
        ))),
    }
}

/// Loads the optional `preg_split()` limit, using PHP's default `-1`.
fn load_limit_arg(ctx: &mut FunctionContext<'_>, limit: Option<ValueId>, reg: &str) -> Result<()> {
    let Some(limit) = limit else {
        abi::emit_load_int_immediate(ctx.emitter, reg, -1);
        return Ok(());
    };
    require_integer_like(ctx.load_value_to_reg(limit, reg)?, "preg_split limit")
}

/// Loads the optional `preg_split()` flags, using PHP's default `0`.
pub(super) fn load_flags_arg(ctx: &mut FunctionContext<'_>, flags: Option<ValueId>, reg: &str) -> Result<()> {
    let Some(flags) = flags else {
        abi::emit_load_int_immediate(ctx.emitter, reg, 0);
        return Ok(());
    };
    require_integer_like(ctx.load_value_to_reg(flags, reg)?, "preg_split flags")
}

/// Loads the optional `preg_match_all()` start offset, using PHP's default `0`.
fn load_offset_arg(ctx: &mut FunctionContext<'_>, offset: Option<ValueId>, reg: &str) -> Result<()> {
    let Some(offset) = offset else {
        abi::emit_load_int_immediate(ctx.emitter, reg, 0);
        return Ok(());
    };
    require_integer_like(ctx.load_value_to_reg(offset, reg)?, "preg_match_all offset")
}

/// Verifies that a regex string operand is statically string-shaped.
fn require_string(ty: PhpType, context: &str) -> Result<()> {
    if ty == PhpType::Str {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        context, ty
    )))
}

/// Verifies that a regex integer option is statically integer-like.
pub(super) fn require_integer_like(ty: PhpType, context: &str) -> Result<()> {
    if matches!(ty, PhpType::Int | PhpType::Bool) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        context, ty
    )))
}

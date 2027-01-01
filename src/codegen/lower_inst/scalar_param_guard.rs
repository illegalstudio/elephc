//! Purpose:
//! Lowers `Op::ScalarParamGuard`, the runtime check on a boxed `mixed` argument bound to a
//! declared non-nullable `int`/`float`/`string`/`bool` parameter.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction`.
//! - Builtin lowerings whose `int`, `bool` or `string` parameter must refuse what PHP refuses
//!   ([`emit_builtin_int_argument`], e.g. `set_time_limit()`; [`emit_builtin_bool_argument`] and
//!   [`emit_builtin_string_argument`], e.g. `parse_ini_string()`).
//!
//! Key details:
//! - The hot path reads the cell's tag and branches once; everything else lives in the
//!   function's out-of-line cold section (`FunctionContext::emit_cold_path`), so the check
//!   adds no EIR basic block and loop passes keep seeing a straight-line body.
//! - The cold path peels nested cells, re-checks, accepts a `Stringable` object for a
//!   coercive `string`, and otherwise throws `TypeError` with PHP's value-type name: the
//!   object's class, `true`/`false` for booleans, `Closure` for callables.
//! - For `int` and `float` the instruction yields the converted value: the hot path loads an
//!   int or float payload directly; the cold path applies PHP's coercive rules (a fully
//!   numeric string converts, a lossy float or float-string to int emits the 8.1+
//!   deprecation, a float outside the int range and every other string throw).
//! - Registers are free to clobber: later instructions reload their operands, and the only
//!   value the instruction leaves is its own result.
//! - A `c` mode flag marks a complete message (`Typed local $t expects int`, a declared scalar
//!   local's refusal): the throw uses it as is, without the refused value's type name.
//! - An `n` mode flag makes a strict `int` take a float with an integral value in the int range,
//!   which may be the `int` PHP computes for `/` or `**`; any other float is still refused.
//! - A builtin's argument (`ir_lower::expr::builtin_arg_binding`) carries PHP's null-argument
//!   deprecation after the message suffix: in coercive mode `null` raises it and binds as zero
//!   instead of being refused.
//! - A virtual call whose overrides bind the parameter differently carries a per-class table
//!   after the message suffix and its receiver as the last operand (or reads the late-bound
//!   called class). Only the cold path reads it: the receiver's class selects the message of
//!   the method PHP runs, or the unchecked binding when that method accepts more.
//! - Descriptor invokers (calls through a callable value) have no `FunctionContext`; their
//!   coercive `int`/`float` binding calls the module helpers `emit_invoker_numeric_param_helpers`
//!   emits once from this same conversion code.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Immediate, Instruction};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::store_if_result;

/// The numeric parameter kinds whose guard yields the converted value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numeric {
    Int,
    Float,
}

/// Decodes the numeric target and strictness of a mode letter, or `None` for string/bool.
fn numeric_mode(mode: char) -> Option<(Numeric, bool)> {
    match mode {
        'i' => Some((Numeric::Int, false)),
        'I' => Some((Numeric::Int, true)),
        'f' => Some((Numeric::Float, false)),
        'F' => Some((Numeric::Float, true)),
        _ => None,
    }
}

/// The acceptance rule encoded in the instruction's mode letter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Coercive mode: any scalar; `string` also takes a `Stringable` object.
    Coercive { string: bool },
    /// `strict_types=1`: exactly this runtime tag, plus int for a `float` parameter.
    Strict { tag: i64, int_widens: bool },
}

impl Rule {
    /// Decodes the mode letter written by EIR lowering.
    fn parse(mode: char) -> Option<Self> {
        Some(match mode {
            's' => Rule::Coercive { string: true },
            'i' | 'f' | 'b' => Rule::Coercive { string: false },
            'S' => Rule::Strict { tag: 1, int_widens: false },
            'I' => Rule::Strict { tag: 0, int_widens: false },
            'F' => Rule::Strict { tag: 2, int_widens: true },
            'B' => Rule::Strict { tag: 3, int_widens: false },
            _ => return None,
        })
    }

    /// Returns whether a statically known scalar operand type passes without a runtime test.
    fn accepts_static(self, ty: &PhpType) -> bool {
        let tag = match ty {
            PhpType::Int => 0,
            PhpType::Str => 1,
            PhpType::Float => 2,
            PhpType::Bool | PhpType::False => 3,
            _ => return false,
        };
        match self {
            Rule::Coercive { .. } => true,
            Rule::Strict { tag: expected, int_widens } => tag == expected || (int_widens && tag == 0),
        }
    }
}

/// Lowers one scalar-parameter guard: fast tag test inline, rejection out of line.
pub(in crate::codegen::lower_inst) fn lower_scalar_param_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = *inst.operands.first().ok_or_else(|| {
        CodegenIrError::unsupported("scalar_param_guard without operand".to_string())
    })?;
    let Some(Immediate::Data(data_id)) = inst.immediate else {
        return Err(CodegenIrError::unsupported(
            "scalar_param_guard without a message immediate".to_string(),
        ));
    };
    let encoded = ctx
        .module
        .data
        .strings
        .get(data_id.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?;
    let mut parts = encoded.splitn(3, '\u{1f}');
    let (Some(mode), Some(prefix), Some(suffix)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(CodegenIrError::unsupported("malformed scalar_param_guard message".to_string()));
    };
    let rule = mode
        .chars()
        .next()
        .and_then(Rule::parse)
        .ok_or_else(|| CodegenIrError::unsupported(format!("unknown scalar_param_guard mode {mode}")))?;
    let strict = matches!(rule, Rule::Strict { .. });
    let (suffix, null_binding) = match suffix.split_once('\u{1f}') {
        Some((suffix, message)) => (suffix, (!strict).then(|| message.to_string())),
        None => (suffix, None),
    };
    let null_binding = null_binding.as_deref();
    let (suffix, dispatch) = match suffix.split_once('\u{1e}') {
        Some((suffix, table)) => (suffix, OverrideDispatch::parse(ctx, table)),
        None => (suffix, None),
    };
    let (prefix, suffix) = (prefix.to_string(), suffix.to_string());
    let numeric = mode.chars().next().and_then(numeric_mode);
    // Flags after the mode letter. `r`: the operands after the checked value are owned
    // temporaries no cleanup root covers, so the refusal releases them before throwing; a
    // receiver the per-class table reads is the last operand and is never released here.
    // `c`: `prefix` is the complete message.
    // The receiver is decided from the encoding alone (as the receiver-lease pass does), not
    // from whether a group's classes survived into this module: the last operand is never a
    // release operand.
    let flags: String = mode.chars().skip(1).collect();
    let complete = flags.contains('c');
    let integral = flags.contains('n');
    let receiver_operand = crate::ir::scalar_param_guard_reads_receiver(&encoded);
    let releases: Vec<crate::ir::ValueId> = if flags.contains('r') {
        let end = inst.operands.len() - usize::from(receiver_operand);
        inst.operands[1..end].to_vec()
    } else {
        Vec::new()
    };
    let receiver = receiver_operand.then(|| *inst.operands.last().expect("guard receiver operand"));

    // Constant folding can retype the operand under the guard; a raw value is decided now.
    let loaded = ctx.load_value_to_result(value)?.codegen_repr();
    if !matches!(loaded, PhpType::Mixed | PhpType::Union(_)) {
        if rule.accepts_static(&loaded) {
            if let Some((target, _)) = numeric {
                emit_static_numeric_conversion(ctx, &loaded, target, &prefix, &suffix, complete);
                return store_if_result(ctx, inst);
            }
            return Ok(());
        }
        if integral && loaded == PhpType::Float {
            let refuse = ctx.next_label("scalar_param_guard_static_refuse");
            let done = ctx.next_label("scalar_param_guard_static_done");
            emit_integral_float_to_int(ctx, &refuse);
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&refuse);
            super::exceptions::emit_type_error(ctx, &refusal_message(&prefix, "float", &suffix, complete));
            ctx.emitter.label(&done);
            return store_if_result(ctx, inst);
        }
        if let (Some(message), PhpType::Void | PhpType::Never) = (null_binding, &loaded) {
            emit_deprecated_null(ctx, inst, message);
            if let Some((target, _)) = numeric {
                emit_zero_numeric_result(ctx, target);
                return store_if_result(ctx, inst);
            }
            return Ok(());
        }
        if matches!(loaded, PhpType::Bool | PhpType::False) && dispatch.is_none() && !complete {
            emit_strict_bool_refusal(ctx, &prefix, &suffix);
            return Ok(());
        }
        let given = match loaded {
            PhpType::Int => "int",
            PhpType::Str => "string",
            PhpType::Float => "float",
            PhpType::Bool | PhpType::False => "bool",
            PhpType::Void => "null",
            PhpType::Array(_) | PhpType::AssocArray { .. } => "array",
            PhpType::Callable => "Closure",
            _ => "object",
        };
        if let Some(dispatch) = &dispatch {
            // -- a raw refused value: the receiver's selected method decides --
            let labels = emit_override_dispatch(ctx, dispatch, receiver)?;
            super::exceptions::emit_type_error(ctx, &refusal_message(&prefix, given, &suffix, complete));
            let done = ctx.next_label("scalar_param_guard_static_dispatch_done");
            for (group, label) in dispatch.groups.iter().zip(&labels) {
                ctx.emitter.label(label);
                if group.accept {
                    if let Some((target, _)) = numeric {
                        // The unchecked binding of a refused raw value (null) is zero.
                        emit_zero_numeric_result(ctx, target);
                    }
                    abi::emit_jump(ctx.emitter, &done);
                } else {
                    super::exceptions::emit_type_error(
                        ctx,
                        &refusal_message(&group.prefix, given, &suffix, complete),
                    );
                }
            }
            ctx.emitter.label(&done);
            if numeric.is_some() {
                return store_if_result(ctx, inst);
            }
            return Ok(());
        }
        super::exceptions::emit_type_error(ctx, &refusal_message(&prefix, given, &suffix, complete));
        return Ok(());
    }

    let cold = ctx.next_label("scalar_param_guard_cold");
    let done = ctx.next_label("scalar_param_guard_done");
    if let Some((target, strict)) = numeric {
        emit_numeric_hot_check(ctx, target, strict, &cold, &done);
    } else {
        emit_hot_check(ctx, rule, &cold, &done);
    }
    ctx.emitter.label(&done);
    ctx.emit_cold_path(|ctx| {
        ctx.emitter.label(&cold);
        let labels = match &dispatch {
            Some(dispatch) => emit_override_dispatch(ctx, dispatch, receiver)?,
            None => Vec::new(),
        };
        // -- the method the call names (and every receiver class that selects it) --
        emit_refusal_check(
            ctx, inst, value, rule, numeric, &done, &prefix, &suffix, &releases, complete, integral, null_binding,
        )?;
        for (group, label) in dispatch.iter().flat_map(|dispatch| &dispatch.groups).zip(&labels) {
            ctx.emitter.label(label);
            if group.accept {
                // -- the selected override accepts more: bind as an unchecked argument --
                emit_unchecked_binding(ctx, value, numeric.map(|(target, _)| target), &done)?;
                continue;
            }
            // -- the selected override refuses the value with its own name and line --
            let mut site_inst = inst.clone();
            if group.site.is_some() {
                site_inst.span = group.site;
            }
            emit_refusal_check(
                ctx, &site_inst, value, rule, numeric, &done, &group.prefix, &suffix, &releases, complete,
                integral, null_binding,
            )?;
        }
        Ok(())
    })?;
    if numeric.is_some() {
        return store_if_result(ctx, inst);
    }
    Ok(())
}

/// Emits the cold-path check (conversion, acceptance or `TypeError`) for one message prefix.
#[allow(clippy::too_many_arguments)]
fn emit_refusal_check(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    rule: Rule,
    numeric: Option<(Numeric, bool)>,
    done: &str,
    prefix: &str,
    suffix: &str,
    releases: &[crate::ir::ValueId],
    complete: bool,
    integral: bool,
    null_binding: Option<&str>,
) -> Result<()> {
    match numeric {
        Some((target, strict)) => emit_numeric_cold_check(
            ctx, inst, value, target, strict, done, prefix, suffix, releases, complete, integral, null_binding,
        ),
        None => emit_cold_check(
            ctx, inst, value, rule, done, prefix, suffix, releases, complete, null_binding,
        ),
    }
}

/// Raises PHP's deprecation for `null` passed to a builtin's non-nullable scalar parameter, at
/// the call's line.
fn emit_deprecated_null(ctx: &mut FunctionContext<'_>, inst: &Instruction, message: &str) {
    super::core_builtins::publish_diagnostic_site(ctx, inst);
    super::runtime_class_messages::emit_static_diagnostic(ctx, &format!("Deprecated: {message}\n"), true);
}

/// Returns a refusal's message: `prefix` + the refused value's type name + `suffix`, or
/// `prefix` alone when it is `complete`.
fn refusal_message(prefix: &str, given: &str, suffix: &str, complete: bool) -> String {
    if complete { prefix.to_string() } else { format!("{prefix}{given}{suffix}") }
}

/// One receiver-class group of an [`OverrideDispatch`].
struct OverrideGroup {
    /// The selected method accepts more than the declared scalar: bind without the check.
    accept: bool,
    class_ids: Vec<u64>,
    /// The selected method's message prefix (`B::m(): Argument #1 ($s) must be of type string, `).
    prefix: String,
    /// Where the selected method declares the parameter (the `int` precision deprecation's site).
    site: Option<crate::span::Span>,
}

/// The per-class table EIR lowering appends to a guard whose overrides bind differently.
struct OverrideDispatch {
    /// The late-bound called class selects the method; otherwise the receiver operand does.
    late_static: bool,
    groups: Vec<OverrideGroup>,
}

impl OverrideDispatch {
    /// Decodes the table written by EIR lowering; classes absent from the module are dropped.
    fn parse(ctx: &FunctionContext<'_>, table: &str) -> Option<Self> {
        let mut records = table.split('\u{1d}');
        let late_static = match records.next()? {
            "o" => false,
            "l" => true,
            _ => return None,
        };
        let groups = records.filter_map(|record| {
            let mut fields = record.split('\u{1c}');
            let accept = fields.next()? == "a";
            let class_ids = fields.next()?.split(',')
                .filter_map(|class| ctx.module.class_infos.get(class).map(|info| info.class_id))
                .collect::<Vec<_>>();
            let prefix = fields.next()?.to_string();
            let site = fields.next().and_then(|site| {
                let mut parts = site.split(':').map(str::parse::<u32>);
                match (parts.next(), parts.next(), parts.next()) {
                    (Some(Ok(line)), Some(Ok(col)), Some(Ok(source))) => {
                        Some(crate::span::Span::new_in_source(line, col, source))
                    }
                    _ => None,
                }
            });
            (!class_ids.is_empty()).then_some(OverrideGroup { accept, class_ids, prefix, site })
        }).collect::<Vec<_>>();
        (!groups.is_empty()).then_some(Self { late_static, groups })
    }
}

/// Branches to one fresh label per group when the receiver's runtime class is listed there,
/// and falls through for every other class (the method the call names), a null receiver,
/// or a class declared at run time. Returns the group labels, in order.
fn emit_override_dispatch(
    ctx: &mut FunctionContext<'_>,
    dispatch: &OverrideDispatch,
    receiver: Option<crate::ir::ValueId>,
) -> Result<Vec<String>> {
    let labels = dispatch.groups.iter()
        .map(|_| ctx.next_label("scalar_param_guard_override"))
        .collect::<Vec<_>>();
    let named = ctx.next_label("scalar_param_guard_named_method");
    let class_id = abi::int_result_reg(ctx.emitter);
    // -- cold path: load the runtime class that selects the method --
    if dispatch.late_static {
        let called = super::static_method_calls::resolve_static_method_receiver(ctx, "static")
            .and_then(|class| super::static_method_calls::resolve_static_called_class_arg(ctx, "static", &class));
        match called {
            Ok(called) => super::direct_calls::materialize_called_class_id(ctx, &called)?,
            Err(_) => {
                abi::emit_jump(ctx.emitter, &named);
                ctx.emitter.label(&named);
                return Ok(labels);
            }
        }
    } else {
        let receiver = receiver.expect("guard receiver operand");
        let loaded = ctx.load_value_to_result(receiver)?.codegen_repr();
        if matches!(loaded, PhpType::Mixed | PhpType::Union(_)) {
            // A boxed receiver (`?C`) holds the object pointer in the unboxed payload.
            emit_branch_if_null_cell(ctx, &named);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            emit_tag_not_equal_branch(ctx, 6, &named);
            let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
            super::enums::emit_move_reg(ctx, class_id, payload);
        } else if !matches!(loaded, PhpType::Object(_)) {
            abi::emit_jump(ctx.emitter, &named);
            ctx.emitter.label(&named);
            return Ok(labels);
        }
        emit_branch_if_null_cell(ctx, &named);
        abi::emit_load_from_address(ctx.emitter, class_id, class_id, 0);
    }
    // -- cold path: each listed class selects its group --
    let compare = abi::secondary_scratch_reg(ctx.emitter);
    for (group, label) in dispatch.groups.iter().zip(&labels) {
        for id in &group.class_ids {
            abi::emit_load_int_immediate(ctx.emitter, compare, *id as i64);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp {class_id}, {compare}")); // does the runtime class select this group's method?
                    ctx.emitter.instruction(&format!("b.eq {label}"));          // check against the method that class runs
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp {class_id}, {compare}")); // does the runtime class select this group's method?
                    ctx.emitter.instruction(&format!("je {label}"));            // check against the method that class runs
                }
            }
        }
    }
    ctx.emitter.label(&named);
    Ok(labels)
}

/// Binds the boxed value the way the call did before the check existed, for a selected
/// override that accepts more: `string`/`bool` keep the conversion that follows, `int`/`float`
/// take the generic Mixed cast into the result register.
fn emit_unchecked_binding(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    numeric: Option<Numeric>,
    done: &str,
) -> Result<()> {
    if let Some(target) = numeric {
        ctx.load_value_to_result(value)?;
        if ctx.emitter.target.arch == Arch::X86_64 {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the boxed argument as the SysV first argument too
        }
        let helper = match target {
            Numeric::Int => "__rt_mixed_cast_int",
            Numeric::Float => "__rt_mixed_cast_float",
        };
        abi::emit_call_label(ctx.emitter, helper);
    }
    abi::emit_jump(ctx.emitter, done);
    Ok(())
}

/// Leaves zero in the numeric result register (an unchecked raw null binds as 0 or 0.0).
fn emit_zero_numeric_result(ctx: &mut FunctionContext<'_>, target: Numeric) {
    match (ctx.emitter.target.arch, target) {
        (Arch::AArch64, Numeric::Int) => ctx.emitter.instruction("mov x0, #0"), // an unchecked null binds as int 0
        (Arch::AArch64, Numeric::Float) => ctx.emitter.instruction("fmov d0, xzr"), // an unchecked null binds as float 0.0
        (Arch::X86_64, Numeric::Int) => ctx.emitter.instruction("xor eax, eax"), // an unchecked null binds as int 0
        (Arch::X86_64, Numeric::Float) => ctx.emitter.instruction("pxor xmm0, xmm0"), // an unchecked null binds as float 0.0
    }
}

/// Converts a raw scalar operand (left by a pass that retyped the guard's operand) to the
/// numeric parameter with the same rules as the cold path; nothing is reinterpreted.
///
/// An int or bool payload is already the integer word, and a float is already the float
/// result; a string goes through the numeric scan (and the int precision diagnostics), and a
/// float bound to `int` through the float precision diagnostics. A refused value throws with
/// its static type name.
fn emit_static_numeric_conversion(
    ctx: &mut FunctionContext<'_>,
    loaded: &PhpType,
    target: Numeric,
    prefix: &str,
    suffix: &str,
    complete: bool,
) {
    let refuse = ctx.next_label("scalar_param_guard_static_refuse");
    let done = ctx.next_label("scalar_param_guard_static_done");
    match (loaded, target) {
        (PhpType::Float, Numeric::Float) => {}
        (PhpType::Float, Numeric::Int) => {
            // -- a raw float bound to int: PHP's precision deprecation or range refusal --
            super::builtins::strings::emit_float_result_int_coercion_diagnostics(ctx, &refuse);
        }
        (PhpType::Str, Numeric::Int) => {
            // -- a raw string bound to int: the numeric scan and precision diagnostics --
            let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
            let (string_ptr, _) = abi::string_result_regs(ctx.emitter);
            if string_ptr != payload {
                ctx.emitter.instruction(&format!("mov {payload}, {string_ptr}")); // stage the string pointer where the numeric scan reads it
            }
            emit_string_to_int_parameter(ctx, &refuse);
        }
        (PhpType::Str, Numeric::Float) => {
            // -- a raw string bound to float: only a fully numeric string binds --
            abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cbnz x0, 1f");                     // a fully numeric string keeps its parsed float
                    ctx.emitter.instruction(&format!("b {refuse}"));            // any other string is refused
                    ctx.emitter.label("1");
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rax, rax");                   // did the numeric scan accept the whole string?
                    ctx.emitter.instruction(&format!("jz {refuse}"));           // any other string is refused
                }
            }
        }
        (_, Numeric::Float) => emit_int_result_to_float(ctx),
        (_, Numeric::Int) => {}
    }
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&refuse);
    let given = if matches!(loaded, PhpType::Str) { "string" } else { "float" };
    super::exceptions::emit_type_error(ctx, &refusal_message(prefix, given, suffix, complete));
    ctx.emitter.label(&done);
}

/// Binds a string (pointer in the Mixed unbox payload register, length in the string length
/// register) to an `int` parameter, leaving the integer in the int result register or jumping
/// to `refuse`.
///
/// An integer-form string is parsed exactly by `__rt_str_numeric_value`, so every value of the
/// int range binds unchanged (`"9223372036854775807"`, `"9007199254740993"`); a value outside
/// it is classified as float-form. Only a float-form string goes through the float path, with
/// PHP's float-string precision deprecation and range refusal; a non-numeric one is refused.
pub(in crate::codegen::lower_inst) fn emit_string_to_int_parameter(ctx: &mut FunctionContext<'_>, refuse: &str) {
    let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let (_, length) = abi::string_result_regs(ctx.emitter);
    let float_form = ctx.next_label("scalar_param_guard_float_string");
    let refused = ctx.next_label("scalar_param_guard_string_refused");
    let exact = ctx.next_label("scalar_param_guard_exact_int");
    let (scratch_lo, scratch_hi) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    // -- classify the whole string: exact integer, float form, or not numeric --
    abi::emit_push_reg_pair(ctx.emitter, payload, length);
    let ptr_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let len_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    // The pointer moves first: on AArch64 the length argument register is the payload register.
    abi::emit_reg_move(ctx.emitter, ptr_arg, payload);
    abi::emit_reg_move(ctx.emitter, len_arg, length);
    abi::emit_call_label(ctx.emitter, "__rt_str_numeric_value");
    let tag = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz {length}, {refused}"));      // only a whole-string numeric spelling binds
            ctx.emitter.instruction(&format!("cbz {tag}, {exact}"));            // tag 0: the classifier parsed an exact integer
            ctx.emitter.instruction(&format!("b {float_form}"));                // any other numeric spelling is float-form
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {length}, {length}"));       // set flags from the whole-string numeric status
            ctx.emitter.instruction(&format!("jne {refused}"));                 // only a whole-string numeric spelling binds
            ctx.emitter.instruction(&format!("test {tag}, {tag}"));             // tag 0: the classifier parsed an exact integer
            ctx.emitter.instruction(&format!("je {exact}"));                    // bind the exact integer
            ctx.emitter.instruction(&format!("jmp {float_form}"));              // any other numeric spelling is float-form
        }
    }
    // -- an integer-form string binds its exact value --
    ctx.emitter.label(&exact);
    super::enums::emit_move_reg(ctx, tag, payload);
    abi::emit_pop_reg_pair(ctx.emitter, scratch_lo, scratch_hi);
    let done = ctx.next_label("scalar_param_guard_string_int_done");
    abi::emit_jump(ctx.emitter, &done);
    // -- a non-numeric string is refused --
    ctx.emitter.label(&refused);
    abi::emit_pop_reg_pair(ctx.emitter, scratch_lo, scratch_hi);
    abi::emit_jump(ctx.emitter, refuse);
    // -- a float-form string takes the float-string precision and range rules --
    ctx.emitter.label(&float_form);
    abi::emit_pop_reg_pair(ctx.emitter, payload, length);
    super::objects::emit_string_into_int_diagnostics(ctx, refuse);
    ctx.emitter.label(&done);
}

/// A builtin's scalar parameter as PHP names it in its diagnostics, and the call site's mode.
pub(in crate::codegen::lower_inst) struct BuiltinScalarParam<'a> {
    /// The builtin's PHP name, e.g. `set_time_limit`.
    pub(in crate::codegen::lower_inst) function: &'a str,
    /// The 1-based argument position.
    pub(in crate::codegen::lower_inst) position: usize,
    /// The parameter's name, without `$`.
    pub(in crate::codegen::lower_inst) name: &'a str,
    /// Whether the calling file declared `strict_types=1`.
    pub(in crate::codegen::lower_inst) strict: bool,
}

impl BuiltinScalarParam<'_> {
    /// Returns the `TypeError` message for a parameter of type `ty`, up to the refused value's
    /// type name.
    fn refusal_prefix(&self, ty: &str) -> String {
        format!("{}(): Argument #{} (${}) must be of type {ty}, ", self.function, self.position, self.name)
    }

    /// Emits PHP 8.1's deprecation for `null` bound to the non-nullable parameter of type `ty`
    /// in coercive mode, then leaves the 0 it binds as (`0` or `false`) in the int result
    /// register.
    fn emit_null_binding(&self, ctx: &mut FunctionContext<'_>, ty: &str) {
        let message = format!(
            "Deprecated: {}(): Passing null to parameter #{} (${}) of type {ty} is deprecated\n",
            self.function, self.position, self.name
        );
        super::runtime_class_messages::emit_static_diagnostic(ctx, &message, true);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    }
}

/// Binds a builtin's `int` argument by PHP's parameter rules, leaving the integer in the int
/// result register.
///
/// Under `strict_types=1` only an int binds: any other value throws
/// `TypeError(<prefix> . <type name> . " given")`, booleans named `true`/`false`, before
/// anything converts it. In coercive mode a string, raw or boxed, binds only through the numeric
/// scan the user-function guard uses (an integer-form string exactly, a float-form one after
/// the precision deprecation and range refusal), `null` binds as 0 after PHP's null-argument
/// deprecation, a float and a bool keep `load_as_int()`'s weak conversion, and a non-numeric
/// string or an array, object, resource or closure, raw or boxed, throws.
pub(in crate::codegen::lower_inst) fn emit_builtin_int_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
) -> Result<()> {
    let prefix = param.refusal_prefix("int");
    if matches!(ctx.raw_value_php_type(value)?, PhpType::Resource(_)) {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}resource given"));
        return Ok(());
    }
    let given = match ctx.load_value_to_result(value)?.codegen_repr() {
        PhpType::Int => return Ok(()),
        PhpType::Mixed | PhpType::Union(_) => {
            return emit_boxed_builtin_int_argument(ctx, value, param, &prefix);
        }
        PhpType::TaggedScalar => {
            emit_tagged_builtin_int_argument(ctx, param, &prefix, "int");
            return Ok(());
        }
        PhpType::Void if !param.strict => {
            param.emit_null_binding(ctx, "int");
            return Ok(());
        }
        PhpType::Str if !param.strict => {
            emit_static_numeric_conversion(ctx, &PhpType::Str, Numeric::Int, &prefix, " given", false);
            return Ok(());
        }
        PhpType::Void => "null",
        PhpType::Str => "string",
        PhpType::Float if param.strict => "float",
        PhpType::Bool if param.strict => {
            emit_strict_bool_refusal(ctx, &prefix, " given");
            return Ok(());
        }
        // A static callable reaches this guard with the types the checker refuses elsewhere.
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => "array",
        PhpType::Callable | PhpType::DeclaredCallable => "Closure",
        // An object, an enum case included, is refused with its runtime class name (a child
        // passed through a parent-typed value names the child); `load_as_int()` has no object
        // conversion. The object pointer is already in the result register.
        PhpType::Object(_) => return emit_object_refusal(ctx, &prefix),
        _ => return super::builtins::strings::load_as_int(ctx, value, param.function),
    };
    super::exceptions::emit_type_error(ctx, &format!("{prefix}{given} given"));
    Ok(())
}

/// Throws a strict call's `TypeError` for the bool in the int result register, naming it
/// `true` or `false` as PHP does.
fn emit_strict_bool_refusal(ctx: &mut FunctionContext<'_>, prefix: &str, suffix: &str) {
    let falsy = ctx.next_label("builtin_int_argument_false");
    let value = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("cbz {value}, {falsy}")), // a zero bool is PHP false
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {value}, {value}"));         // inspect the refused bool
            ctx.emitter.instruction(&format!("jz {falsy}"));                    // a zero bool is PHP false
        }
    }
    super::exceptions::emit_type_error(ctx, &format!("{prefix}true{suffix}"));
    ctx.emitter.label(&falsy);
    super::exceptions::emit_type_error(ctx, &format!("{prefix}false{suffix}"));
}

/// Binds an inline `int|null` argument to a parameter of type `ty` (`int` or `float`): the int
/// binds into the int result register, and null takes the coercive deprecation (binding 0) or,
/// under `strict_types=1`, the `TypeError`.
fn emit_tagged_builtin_int_argument(
    ctx: &mut FunctionContext<'_>,
    param: &BuiltinScalarParam<'_>,
    prefix: &str,
    ty: &str,
) {
    let null_label = ctx.next_label("builtin_int_argument_tagged_null");
    let done = ctx.next_label("builtin_int_argument_tagged_done");
    // -- an int payload binds as it is, already in the int result register --
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null_label);
    if param.strict {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}null given"));
    } else {
        param.emit_null_binding(ctx, ty);
    }
    ctx.emitter.label(&done);
}

/// Binds a boxed builtin `int` argument. An int binds in both modes. In coercive mode a float
/// or bool keeps the weak conversion, a string takes the numeric scan and null the deprecation;
/// every other tag, and under `strict_types=1` every tag but int, throws with PHP's name for
/// the value's type.
fn emit_boxed_builtin_int_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    prefix: &str,
) -> Result<()> {
    let string_label = ctx.next_label("builtin_int_argument_string");
    let null_arg = ctx.next_label("builtin_int_argument_null_arg");
    let convert = ctx.next_label("builtin_int_argument_convert");
    let refuse = ctx.next_label("builtin_int_argument_refuse");
    let null_label = ctx.next_label("builtin_int_argument_null");
    let done = ctx.next_label("builtin_int_argument_done");
    let tag = abi::int_result_reg(ctx.emitter);
    // -- dispatch on the boxed value's tag --
    emit_branch_if_null_cell(ctx, if param.strict { &refuse } else { &null_arg });
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 0, &convert);
    if !param.strict {
        super::enums::emit_mixed_tag_branch(ctx, tag, 1, &string_label);
        super::enums::emit_mixed_tag_branch(ctx, tag, 8, &null_arg);
        for scalar in [2, 3] {
            super::enums::emit_mixed_tag_branch(ctx, tag, scalar, &convert);
        }
    }
    abi::emit_jump(ctx.emitter, &refuse);
    if !param.strict {
        // -- coercive: a boxed string binds only through the numeric scan --
        ctx.emitter.label(&string_label);
        emit_string_to_int_parameter(ctx, &refuse);
        abi::emit_jump(ctx.emitter, &done);
        // -- coercive: null binds as 0 after the deprecation --
        ctx.emitter.label(&null_arg);
        param.emit_null_binding(ctx, "int");
        abi::emit_jump(ctx.emitter, &done);
    }
    // -- an int (or, coercively, a float or bool) keeps the weak conversion --
    ctx.emitter.label(&convert);
    super::builtins::strings::load_as_int(ctx, value, param.function)?;
    abi::emit_jump(ctx.emitter, &done);
    // -- anything else is refused with PHP's name for its type --
    ctx.emitter.label(&refuse);
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, " given", &[], false)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Binds a builtin's `float` argument by PHP's parameter rules, leaving the double in the float
/// result register.
///
/// An int binds in both modes, widened as PHP widens it. Under `strict_types=1` any other value
/// but a float throws `TypeError(<prefix> . <type name> . " given")`, booleans named
/// `true`/`false`, before anything converts it. In coercive mode a bool binds as 0.0 or 1.0, a
/// string, raw or boxed, binds only when it is wholly numeric (leading and trailing whitespace
/// allowed), `null` binds as 0.0 after PHP's null-argument deprecation, and a non-numeric string
/// or an array, object, resource or closure, raw or boxed, throws.
pub(in crate::codegen::lower_inst) fn emit_builtin_float_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
) -> Result<()> {
    let prefix = param.refusal_prefix("float");
    if matches!(ctx.raw_value_php_type(value)?, PhpType::Resource(_)) {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}resource given"));
        return Ok(());
    }
    let given = match ctx.load_value_to_result(value)?.codegen_repr() {
        PhpType::Float => return Ok(()),
        PhpType::Int => {
            emit_int_result_to_float(ctx);
            return Ok(());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            return emit_boxed_builtin_float_argument(ctx, value, param, &prefix);
        }
        PhpType::TaggedScalar => {
            emit_tagged_builtin_int_argument(ctx, param, &prefix, "float");
            emit_int_result_to_float(ctx);
            return Ok(());
        }
        PhpType::Void if !param.strict => {
            param.emit_null_binding(ctx, "float");
            emit_int_result_to_float(ctx);
            return Ok(());
        }
        PhpType::Bool if !param.strict => {
            emit_int_result_to_float(ctx);
            return Ok(());
        }
        PhpType::Str if !param.strict => {
            emit_static_numeric_conversion(ctx, &PhpType::Str, Numeric::Float, &prefix, " given", false);
            return Ok(());
        }
        PhpType::Void => "null",
        PhpType::Str => "string",
        PhpType::Bool => {
            emit_strict_bool_refusal(ctx, &prefix, " given");
            return Ok(());
        }
        // A static callable reaches this guard with the types the checker refuses elsewhere.
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => "array",
        PhpType::Callable | PhpType::DeclaredCallable => "Closure",
        // An object is refused with its runtime class name; the pointer is in the result register.
        PhpType::Object(_) => return emit_object_refusal(ctx, &prefix),
        _ => return super::builtins::strings::load_as_float(ctx, value, param.function),
    };
    super::exceptions::emit_type_error(ctx, &format!("{prefix}{given} given"));
    Ok(())
}

/// Binds a boxed builtin `float` argument. An int or a float binds in both modes. In coercive
/// mode a bool binds as 0.0 or 1.0, a string through the numeric scan and null after the
/// deprecation; every other tag, and under `strict_types=1` every tag but int and float, throws
/// with PHP's name for the value's type.
fn emit_boxed_builtin_float_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    prefix: &str,
) -> Result<()> {
    let string_label = ctx.next_label("builtin_float_argument_string");
    let null_arg = ctx.next_label("builtin_float_argument_null_arg");
    let int_label = ctx.next_label("builtin_float_argument_int");
    let float_label = ctx.next_label("builtin_float_argument_float");
    let refuse = ctx.next_label("builtin_float_argument_refuse");
    let null_label = ctx.next_label("builtin_float_argument_null");
    let done = ctx.next_label("builtin_float_argument_done");
    let tag = abi::int_result_reg(ctx.emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    // -- dispatch on the boxed value's tag --
    emit_branch_if_null_cell(ctx, if param.strict { &refuse } else { &null_arg });
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 0, &int_label);
    super::enums::emit_mixed_tag_branch(ctx, tag, 2, &float_label);
    if !param.strict {
        super::enums::emit_mixed_tag_branch(ctx, tag, 3, &int_label);
        super::enums::emit_mixed_tag_branch(ctx, tag, 1, &string_label);
        super::enums::emit_mixed_tag_branch(ctx, tag, 8, &null_arg);
    }
    abi::emit_jump(ctx.emitter, &refuse);
    if !param.strict {
        // -- coercive: a boxed string binds only when it is wholly numeric --
        ctx.emitter.label(&string_label);
        let (string_ptr, _) = abi::string_result_regs(ctx.emitter);
        if string_ptr != payload {
            ctx.emitter.instruction(&format!("mov {string_ptr}, {payload}"));   // move the unboxed string pointer into the numeric-scan input
        }
        abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbz x0, {refuse}"));          // a string that is not wholly numeric is refused
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // did the numeric scan accept the whole string?
                ctx.emitter.instruction(&format!("jz {refuse}"));               // a string that is not wholly numeric is refused
            }
        }
        abi::emit_jump(ctx.emitter, &done);
        // -- coercive: null binds as 0.0 after the deprecation --
        ctx.emitter.label(&null_arg);
        param.emit_null_binding(ctx, "float");
        emit_int_result_to_float(ctx);
        abi::emit_jump(ctx.emitter, &done);
    }
    // -- an int (or, coercively, a bool) widens to the float parameter --
    ctx.emitter.label(&int_label);
    super::enums::emit_move_reg(ctx, tag, payload);
    emit_int_result_to_float(ctx);
    abi::emit_jump(ctx.emitter, &done);
    // -- a float binds unchanged --
    ctx.emitter.label(&float_label);
    super::mixed_narrowing::emit_float_bits_to_float_result(ctx, payload);
    abi::emit_jump(ctx.emitter, &done);
    // -- anything else is refused with PHP's name for its type --
    ctx.emitter.label(&refuse);
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, " given", &[], false)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Binds a builtin's `bool` argument by PHP's parameter rules, leaving 0 or 1 in the int result
/// register.
///
/// Under `strict_types=1` only a bool binds: any other value throws
/// `TypeError(<prefix> . <type name> . " given")`. In coercive mode an int, a float or a string
/// binds as its truthiness, `null` binds as `false` after PHP's null-argument deprecation, and an
/// array, object, resource or closure throws, raw or boxed, instead of being cast.
pub(in crate::codegen::lower_inst) fn emit_builtin_bool_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
) -> Result<()> {
    let prefix = param.refusal_prefix("bool");
    let raw = ctx.raw_value_php_type(value)?;
    if matches!(raw, PhpType::Resource(_)) {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}resource given"));
        return Ok(());
    }
    let given = match raw.codegen_repr() {
        PhpType::Bool | PhpType::False => {
            ctx.load_value_to_result(value)?;
            super::predicates::emit_int_result_nonzero_bool(ctx);
            return Ok(());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(value)?;
            return emit_boxed_builtin_bool_argument(ctx, value, param, &prefix);
        }
        PhpType::Int if !param.strict => {
            ctx.load_value_to_result(value)?;
            super::predicates::emit_int_result_nonzero_bool(ctx);
            return Ok(());
        }
        PhpType::Float if !param.strict => {
            ctx.load_value_to_result(value)?;
            super::predicates::emit_float_result_nonzero_bool(ctx);
            return Ok(());
        }
        PhpType::Str if !param.strict => return super::predicates::emit_string_truthiness(ctx, value),
        PhpType::Void | PhpType::Never if !param.strict => {
            param.emit_null_binding(ctx, "bool");
            return Ok(());
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            emit_tagged_builtin_bool_argument(ctx, param, &prefix);
            return Ok(());
        }
        PhpType::Int => "int".to_string(),
        PhpType::Float => "float".to_string(),
        PhpType::Str => "string".to_string(),
        PhpType::Void | PhpType::Never => "null".to_string(),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => "array".to_string(),
        PhpType::Callable | PhpType::DeclaredCallable => "Closure".to_string(),
        PhpType::Object(_) => {
            ctx.load_value_to_result(value)?;
            return emit_object_refusal(ctx, &prefix);
        }
        _ => "object".to_string(),
    };
    super::exceptions::emit_type_error(ctx, &format!("{prefix}{given} given"));
    Ok(())
}

/// Throws `TypeError(prefix . <class> . " given")` for the object pointer in the int result
/// register, naming its runtime class as PHP does: a child passed through a parent-typed value
/// names the child, and an enum case names its enum.
fn emit_object_refusal(ctx: &mut FunctionContext<'_>, prefix: &str) -> Result<()> {
    super::builtins::types::emit_dynamic_object_class_name(ctx, "get_class");
    emit_throw_with_name(ctx, prefix, " given", &[], false)
}

/// Binds an inline `int|null` argument to a `bool` parameter: coercively the int binds as its
/// truthiness and null takes the deprecation; under `strict_types=1` both throw.
fn emit_tagged_builtin_bool_argument(ctx: &mut FunctionContext<'_>, param: &BuiltinScalarParam<'_>, prefix: &str) {
    let null_label = ctx.next_label("builtin_bool_argument_tagged_null");
    let done = ctx.next_label("builtin_bool_argument_tagged_done");
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    if param.strict {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}int given"));
    } else {
        // -- an int payload binds as its truthiness --
        super::predicates::emit_int_result_nonzero_bool(ctx);
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&null_label);
    if param.strict {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}null given"));
    } else {
        param.emit_null_binding(ctx, "bool");
    }
    ctx.emitter.label(&done);
}

/// Binds a boxed builtin `bool` argument (the cell in the int result register). A bool binds in
/// both modes; in coercive mode an int, float or string binds as its truthiness and null takes
/// the deprecation; every other tag, and under `strict_types=1` every tag but bool, throws with
/// PHP's name for the value's type.
fn emit_boxed_builtin_bool_argument(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    prefix: &str,
) -> Result<()> {
    let null_arg = ctx.next_label("builtin_bool_argument_null_arg");
    let convert = ctx.next_label("builtin_bool_argument_convert");
    let refuse = ctx.next_label("builtin_bool_argument_refuse");
    let null_label = ctx.next_label("builtin_bool_argument_null");
    let done = ctx.next_label("builtin_bool_argument_done");
    let tag = abi::int_result_reg(ctx.emitter);
    // -- dispatch on the boxed value's tag --
    emit_branch_if_null_cell(ctx, if param.strict { &refuse } else { &null_arg });
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 3, &convert);
    if !param.strict {
        for scalar in [0, 1, 2] {
            super::enums::emit_mixed_tag_branch(ctx, tag, scalar, &convert);
        }
        super::enums::emit_mixed_tag_branch(ctx, tag, 8, &null_arg);
    }
    abi::emit_jump(ctx.emitter, &refuse);
    if !param.strict {
        // -- coercive: null binds as false after the deprecation --
        ctx.emitter.label(&null_arg);
        param.emit_null_binding(ctx, "bool");
        abi::emit_jump(ctx.emitter, &done);
    }
    // -- a bool (or, coercively, an int, float or string) binds as its truthiness --
    ctx.emitter.label(&convert);
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
    abi::emit_jump(ctx.emitter, &done);
    // -- anything else is refused with PHP's name for its type --
    ctx.emitter.label(&refuse);
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, " given", &[], false)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Binds a builtin's `string` argument by PHP's parameter rules, leaving it in the string result
/// registers.
///
/// Under `strict_types=1` only a string binds: any other value throws
/// `TypeError(<prefix> . <type name> . " given")`, booleans named `true`/`false`. In coercive mode
/// an int, a float or a bool binds as its string form, `null` binds as `""` after PHP's
/// null-argument deprecation, a `Stringable` object binds through its `__toString()`, and an
/// array, a resource, a closure or any other object throws, raw or boxed.
///
/// The text of a `Stringable` object is a fresh heap string: its pointer is stored at the
/// temporary stack slot `owner_slot`, which holds 0 for every borrowed result, so the caller can
/// guard it while later arguments bind and release it once it is consumed.
pub(in crate::codegen::lower_inst) fn emit_builtin_string_argument(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    owner_slot: usize,
) -> Result<()> {
    emit_typed_string_argument(ctx, inst, value, param, owner_slot, "string")
}

/// Binds a builtin's `?string` argument by PHP's parameter rules: `null`, statically, boxed or
/// tagged, branches to `null_label` in both modes; any other value binds as
/// [`emit_builtin_string_argument`] binds a `string`, its refusals naming the type `?string`,
/// and falls through with the text in the string result registers.
pub(in crate::codegen::lower_inst) fn emit_builtin_nullable_string_argument(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    owner_slot: usize,
    null_label: &str,
) -> Result<()> {
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    abi::emit_store_to_sp(ctx.emitter, scratch, owner_slot);
    match ctx.raw_value_php_type(value)?.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            abi::emit_jump(ctx.emitter, null_label);
            return Ok(());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            // -- a null cell pointer or a boxed null is php's null --
            ctx.load_value_to_result(value)?;
            emit_branch_if_null_cell(ctx, null_label);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let tag = abi::int_result_reg(ctx.emitter);
            super::enums::emit_mixed_tag_branch(ctx, tag, 8, null_label);
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, null_label);
        }
        _ => {}
    }
    emit_typed_string_argument(ctx, inst, value, param, owner_slot, "?string")
}

/// Binds a `string`-like builtin argument, naming the parameter type `ty` in its refusals.
fn emit_typed_string_argument(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    owner_slot: usize,
    ty: &str,
) -> Result<()> {
    let prefix = param.refusal_prefix(ty);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    abi::emit_store_to_sp(ctx.emitter, scratch, owner_slot);
    let raw = ctx.raw_value_php_type(value)?;
    if matches!(raw, PhpType::Resource(_)) {
        super::exceptions::emit_type_error(ctx, &format!("{prefix}resource given"));
        return Ok(());
    }
    let given = match raw.codegen_repr() {
        PhpType::Str => return ctx.load_string_value_to_regs(value, ptr_reg, len_reg),
        PhpType::Mixed | PhpType::Union(_) => {
            return emit_boxed_builtin_string_argument(ctx, inst, value, param, &prefix, owner_slot);
        }
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False if !param.strict => {
            return super::builtins::strings::load_value_as_string_to_regs(
                ctx, value, param.function, ptr_reg, len_reg,
            );
        }
        PhpType::Void | PhpType::Never if !param.strict => {
            param.emit_null_binding(ctx, "string");
            emit_empty_string(ctx);
            return Ok(());
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            let null_label = ctx.next_label("builtin_string_argument_tagged_null");
            let done = ctx.next_label("builtin_string_argument_tagged_done");
            crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
            if param.strict {
                super::exceptions::emit_type_error(ctx, &format!("{prefix}int given"));
            } else {
                // -- an int payload binds as its decimal text --
                abi::emit_call_label(ctx.emitter, "__rt_itoa");
                abi::emit_jump(ctx.emitter, &done);
            }
            ctx.emitter.label(&null_label);
            if param.strict {
                super::exceptions::emit_type_error(ctx, &format!("{prefix}null given"));
            } else {
                param.emit_null_binding(ctx, "string");
                emit_empty_string(ctx);
            }
            ctx.emitter.label(&done);
            return Ok(());
        }
        PhpType::Bool | PhpType::False => {
            ctx.load_value_to_result(value)?;
            emit_strict_bool_refusal(ctx, &prefix, " given");
            return Ok(());
        }
        PhpType::Int => "int".to_string(),
        PhpType::Float => "float".to_string(),
        PhpType::Void | PhpType::Never => "null".to_string(),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => "array".to_string(),
        PhpType::Callable | PhpType::DeclaredCallable => "Closure".to_string(),
        _ => {
            return super::builtins::strings::load_value_as_string_to_regs(
                ctx, value, param.function, ptr_reg, len_reg,
            );
        }
    };
    super::exceptions::emit_type_error(ctx, &format!("{prefix}{given} given"));
    Ok(())
}

/// Converts the `Stringable` object boxed in the int result register to its text when the
/// program hosts eval, leaving the text in the string result registers and its owner at the
/// temporary stack slot `owner_slot`.
///
/// An eval-declared class has a synthetic negative class id, which `__rt_mixed_cast_string`'s
/// `__toString` table cannot index, so it would bind as `""`. The formatter's
/// `__rt_sprintf_mixed_to_string` dispatches a compiled class through the same table and an
/// eval-declared one through its eval context, and persists the text: its owner word (x0 on
/// AArch64, rcx on x86_64) is the fresh copy the caller releases.
fn emit_eval_aware_object_text(ctx: &mut FunctionContext<'_>, owner_slot: usize) {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #6");                              // select the formatter's raw object record (payload stays in x1)
            ctx.emitter.instruction("mov x2, #0");                              // recover an escaped eval object's owning context when necessary
            abi::emit_call_label(ctx.emitter, "__rt_sprintf_mixed_to_string");
            abi::emit_store_to_sp(ctx.emitter, "x0", owner_slot);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rdi");                            // pass the unboxed object payload
            ctx.emitter.instruction("mov edi, 6");                              // select the formatter's raw object record
            ctx.emitter.instruction("xor edx, edx");                            // recover an escaped eval object's owning context when necessary
            abi::emit_call_label(ctx.emitter, "__rt_sprintf_mixed_to_string");
            abi::emit_store_to_sp(ctx.emitter, "rcx", owner_slot);
        }
    }
}

/// Leaves PHP's empty string in the string result registers: a real empty data string, never
/// a null pointer, which some readers take for the missing-string sentinel.
fn emit_empty_string(ctx: &mut FunctionContext<'_>) {
    let (label, _) = ctx.data.add_string(b"");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
}

/// Binds a boxed builtin `string` argument. A string binds in both modes, borrowed from its
/// cell; in coercive mode an int, float or bool binds as its text, null as `""` after the
/// deprecation, and a `Stringable` object through `__toString()` into an owned string recorded
/// at `owner_slot`; every other tag, and under `strict_types=1` every tag but string, throws
/// with PHP's name for the value's type.
fn emit_boxed_builtin_string_argument(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    param: &BuiltinScalarParam<'_>,
    prefix: &str,
    owner_slot: usize,
) -> Result<()> {
    let null_arg = ctx.next_label("builtin_string_argument_null_arg");
    let object = ctx.next_label("builtin_string_argument_object");
    let convert = ctx.next_label("builtin_string_argument_convert");
    let refuse = ctx.next_label("builtin_string_argument_refuse");
    let null_label = ctx.next_label("builtin_string_argument_null");
    let done = ctx.next_label("builtin_string_argument_done");
    let tag = abi::int_result_reg(ctx.emitter);
    // -- dispatch on the boxed value's tag --
    ctx.load_value_to_result(value)?;
    emit_branch_if_null_cell(ctx, if param.strict { &refuse } else { &null_arg });
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 1, &convert);
    if !param.strict {
        for scalar in [0, 2, 3] {
            super::enums::emit_mixed_tag_branch(ctx, tag, scalar, &convert);
        }
        super::enums::emit_mixed_tag_branch(ctx, tag, 8, &null_arg);
        super::enums::emit_mixed_tag_branch(ctx, tag, 6, &object);
    }
    abi::emit_jump(ctx.emitter, &refuse);
    if !param.strict {
        // -- coercive: null binds as "" after the deprecation --
        ctx.emitter.label(&null_arg);
        param.emit_null_binding(ctx, "string");
        emit_empty_string(ctx);
        abi::emit_jump(ctx.emitter, &done);
        // -- coercive: a Stringable object binds through __toString(), into an owned string --
        ctx.emitter.label(&object);
        if ctx.module.required_runtime_features.eval_bridge {
            super::builtins::lower_eval_object_is_a(ctx, inst, value, "Stringable", false)?;
        } else if let Some((target_id, target_kind)) =
            super::objects::classify_named_target(ctx, "Stringable")
        {
            ctx.load_value_to_reg(value, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
            super::objects::emit_match_call(ctx, target_id, target_kind, "__rt_mixed_instanceof");
        } else {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cbnz x0, 1f");                         // a Stringable object converts below
                ctx.emitter.instruction(&format!("b {refuse}"));                // any other object is refused
                ctx.emitter.label("1");
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // did the Stringable match succeed?
                ctx.emitter.instruction(&format!("jz {refuse}"));               // any other object is refused
            }
        }
        ctx.load_value_to_result(value)?;
        if ctx.module.required_runtime_features.eval_bridge {
            emit_eval_aware_object_text(ctx, owner_slot);
        } else {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            let (ptr_reg, _) = abi::string_result_regs(ctx.emitter);
            abi::emit_store_to_sp(ctx.emitter, ptr_reg, owner_slot);
        }
        abi::emit_jump(ctx.emitter, &done);
    }
    // -- a string (or, coercively, an int, float or bool) binds as its text --
    ctx.emitter.label(&convert);
    super::builtins::strings::emit_mixed_borrowed_string_to_regs(ctx, value)?;
    abi::emit_jump(ctx.emitter, &done);
    // -- anything else is refused with PHP's name for its type --
    ctx.emitter.label(&refuse);
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, " given", &[], false)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Converts the integer result register to a double in the float result register.
fn emit_int_result_to_float(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("scvtf d0, x0"),               // widen the integer argument to the float parameter
        Arch::X86_64 => ctx.emitter.instruction("cvtsi2sd xmm0, rax"),          // widen the integer argument to the float parameter
    }
}

/// Converts the float in the float result register to the int result register, or jumps to
/// `refuse` when it is not exactly an int: a fractional part, NaN, an infinity or a value outside
/// the int range.
fn emit_integral_float_to_int(ctx: &mut FunctionContext<'_>, refuse: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- the conversion saturates, so only an exact round trip below the maximum binds --
            ctx.emitter.instruction("fcvtzs x0, d0");                           // convert toward zero, saturating outside the int range
            ctx.emitter.instruction("scvtf d1, x0");                            // widen the integer back to compare it with the source
            ctx.emitter.instruction("fcmp d1, d0");                             // did the conversion keep the exact value?
            ctx.emitter.instruction("b.eq 1f");                                 // NaN compares unordered and is refused below
            ctx.emitter.instruction(&format!("b {refuse}"));                    // a fractional or out-of-range float is refused
            ctx.emitter.label("1");
            ctx.emitter.instruction("mov x9, #0x7fffffffffffffff");             // 2^63 saturates here and rounds back to itself
            ctx.emitter.instruction("cmp x0, x9");                              // is this the saturated maximum?
            ctx.emitter.instruction("b.ne 1f");                                 // any other integer is the exact value
            ctx.emitter.instruction(&format!("b {refuse}"));                    // 2^63 is outside the int range
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            // -- an out-of-range conversion yields the minimum, which only -2^63 equals --
            ctx.emitter.instruction("cvttsd2si rax, xmm0");                     // convert toward zero, or to the minimum outside the int range
            ctx.emitter.instruction("cvtsi2sd xmm1, rax");                      // widen the integer back to compare it with the source
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // did the conversion keep the exact value?
            ctx.emitter.instruction(&format!("jne {refuse}"));                  // a fractional or out-of-range float is refused
            ctx.emitter.instruction(&format!("jp {refuse}"));                   // NaN compares unordered and is refused
        }
    }
}

/// Emits the inline numeric fast path: an int (or, for `float`, a float) payload is loaded
/// straight from the cell into the result register; every other shape enters the cold path.
fn emit_numeric_hot_check(
    ctx: &mut FunctionContext<'_>,
    target: Numeric,
    strict: bool,
    cold: &str,
    done: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- hot path: read the boxed tag and load an accepted payload inline --
            ctx.emitter.instruction("cbz x0, 1f");                              // a null cell pointer is PHP null: reject out of line
            ctx.emitter.instruction("ldr x9, [x0]");                            // read the boxed value's runtime tag
            if target == Numeric::Float {
                ctx.emitter.instruction("cmp x9, #2");                          // is the payload already a float?
                ctx.emitter.instruction("b.ne 3f");                             // other tags convert or reject below
                ctx.emitter.instruction("ldr x9, [x0, #8]");                    // load the float payload bits
                ctx.emitter.instruction("fmov d0, x9");                         // move the float payload into the float result
                ctx.emitter.instruction(&format!("b {done}"));                  // the float binds unchanged
                ctx.emitter.label("3");
            }
            ctx.emitter.instruction("cmp x9, #0");                              // is the payload an int?
            ctx.emitter.instruction("b.eq 2f");                                 // an int binds (and widens for float)
            if !strict {
                ctx.emitter.instruction("cmp x9, #3");                          // is the payload a bool?
                ctx.emitter.instruction("b.eq 2f");                             // a bool binds coercively as 0 or 1
            }
            ctx.emitter.instruction("b 1f");                                    // every other tag needs the cold path
            ctx.emitter.label("2");
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // load the integer payload
            if target == Numeric::Float {
                ctx.emitter.instruction("scvtf d0, x0");                        // widen the integer to the float parameter
            }
            ctx.emitter.instruction(&format!("b {done}"));                      // the converted value binds
            // -- every refused or converting shape leaves for the cold section --
            ctx.emitter.label("1");
            ctx.emitter.instruction(&format!("b {cold}"));                      // enter the out-of-line conversion path
        }
        Arch::X86_64 => {
            let int_label = ctx.next_label("scalar_param_guard_int");
            // -- hot path: read the boxed tag and load an accepted payload inline --
            ctx.emitter.instruction("test rax, rax");                           // is the boxed cell pointer null?
            ctx.emitter.instruction(&format!("jz {cold}"));                     // a null cell pointer is PHP null: reject out of line
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // read the boxed value's runtime tag
            if target == Numeric::Float {
                let not_float = ctx.next_label("scalar_param_guard_not_float");
                ctx.emitter.instruction("cmp r10, 2");                          // is the payload already a float?
                ctx.emitter.instruction(&format!("jne {not_float}"));           // other tags convert or reject below
                ctx.emitter.instruction("movq xmm0, QWORD PTR [rax + 8]");      // load the float payload into the float result
                ctx.emitter.instruction(&format!("jmp {done}"));                // the float binds unchanged
                ctx.emitter.label(&not_float);
            }
            ctx.emitter.instruction("test r10, r10");                           // is the payload an int?
            ctx.emitter.instruction(&format!("je {int_label}"));                // an int binds (and widens for float)
            if !strict {
                ctx.emitter.instruction("cmp r10, 3");                          // is the payload a bool?
                ctx.emitter.instruction(&format!("je {int_label}"));            // a bool binds coercively as 0 or 1
            }
            // -- every refused or converting shape leaves for the cold section --
            ctx.emitter.instruction(&format!("jmp {cold}"));                    // enter the out-of-line conversion path
            ctx.emitter.label(&int_label);
            ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");            // load the integer payload
            if target == Numeric::Float {
                ctx.emitter.instruction("cvtsi2sd xmm0, rax");                  // widen the integer to the float parameter
            }
            ctx.emitter.instruction(&format!("jmp {done}"));                    // the converted value binds
        }
    }
}

/// Emits the numeric cold path: peel, convert by PHP's coercive (or strict) rules, or throw.
#[allow(clippy::too_many_arguments)]
fn emit_numeric_cold_check(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    target: Numeric,
    strict: bool,
    done: &str,
    prefix: &str,
    suffix: &str,
    releases: &[crate::ir::ValueId],
    complete: bool,
    integral: bool,
    null_binding: Option<&str>,
) -> Result<()> {
    let null_label = ctx.next_label("scalar_param_guard_null");
    // Only a builtin's argument uses this label: allocating it elsewhere would renumber the rest.
    let null_binding = null_binding.map(|message| (message, ctx.next_label("scalar_param_guard_null_bound")));
    let refuse = ctx.next_label("scalar_param_guard_refuse");
    let int_label = ctx.next_label("scalar_param_guard_peeled_int");
    let float_label = ctx.next_label("scalar_param_guard_peeled_float");
    let string_label = ctx.next_label("scalar_param_guard_peeled_string");
    let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let tag = abi::int_result_reg(ctx.emitter);
    // The `int` precision deprecation can enter a user error handler that throws. The owned
    // operands only the refusal would release stay linked as cleanup owners meanwhile, so
    // that exception releases them too; every exit below unlinks them first.
    let protected: &[crate::ir::ValueId] =
        if target == Numeric::Int && !strict { releases } else { &[] };
    let accepted = ctx.next_label("scalar_param_guard_accepted");
    if target == Numeric::Int && !strict {
        // The precision deprecation names the parameter's line (the instruction's span).
        super::core_builtins::publish_diagnostic_site(ctx, inst);
    }
    emit_link_operand_owners(ctx, protected)?;
    // -- cold path: peel nested cells and dispatch on the concrete tag --
    ctx.load_value_to_result(value)?;
    // A null cell is refused through `refuse`, which unlinks the owners and names it `null`.
    emit_branch_if_null_cell(ctx, match &null_binding {
        Some((_, null_bound)) => null_bound,
        None if protected.is_empty() => &null_label,
        None => &refuse,
    });
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 0, &int_label);
    if let Some((_, null_bound)) = &null_binding {
        super::enums::emit_mixed_tag_branch(ctx, tag, 8, null_bound);
    }
    if !strict {
        super::enums::emit_mixed_tag_branch(ctx, tag, 3, &int_label);
        super::enums::emit_mixed_tag_branch(ctx, tag, 1, &string_label);
    }
    if target == Numeric::Float || !strict || integral {
        super::enums::emit_mixed_tag_branch(ctx, tag, 2, &float_label);
    }
    abi::emit_jump(ctx.emitter, &refuse);

    // -- cold path: an int or bool payload binds directly --
    ctx.emitter.label(&int_label);
    super::enums::emit_move_reg(ctx, tag, payload);
    if target == Numeric::Float {
        emit_int_result_to_float(ctx);
    }
    abi::emit_jump(ctx.emitter, &accepted);

    // -- cold path: a float binds to float, or to int after PHP's precision rules --
    ctx.emitter.label(&float_label);
    super::mixed_narrowing::emit_float_bits_to_float_result(ctx, payload);
    if target == Numeric::Int && integral {
        emit_integral_float_to_int(ctx, &refuse);
    } else if target == Numeric::Int {
        super::builtins::strings::emit_float_result_int_coercion_diagnostics(ctx, &refuse);
    }
    abi::emit_jump(ctx.emitter, &accepted);

    // -- cold path: only a fully numeric string binds --
    ctx.emitter.label(&string_label);
    match target {
        Numeric::Int => emit_string_to_int_parameter(ctx, &refuse),
        Numeric::Float => {
            let (string_ptr, _) = abi::string_result_regs(ctx.emitter);
            if string_ptr != payload {
                ctx.emitter.instruction(&format!("mov {string_ptr}, {payload}")); // move the unboxed string pointer into the numeric-scan input
            }
            abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cbnz x0, 1f");                     // a fully numeric string keeps its parsed float
                    ctx.emitter.instruction(&format!("b {refuse}"));            // any other string is refused
                    ctx.emitter.label("1");
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rax, rax");                   // did the numeric scan accept the whole string?
                    ctx.emitter.instruction(&format!("jz {refuse}"));           // any other string is refused
                }
            }
        }
    }
    abi::emit_jump(ctx.emitter, &accepted);

    if let Some((message, null_bound)) = &null_binding {
        // -- cold path: a builtin binds null as zero after the deprecation --
        ctx.emitter.label(null_bound);
        emit_deprecated_null(ctx, inst, message);
        emit_zero_numeric_result(ctx, target);
        abi::emit_jump(ctx.emitter, &accepted);
    }

    // -- accepted: unlink the cleanup owners, the bound value stays in the result register --
    ctx.emitter.label(&accepted);
    emit_unlink_operand_owners(ctx, protected.len());
    abi::emit_jump(ctx.emitter, done);

    // -- message: name the refused value and throw --
    ctx.emitter.label(&refuse);
    emit_unlink_operand_owners(ctx, protected.len());
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, suffix, releases, complete)?;
    Ok(())
}

/// Links each owned operand, from a temporary stack slot, into the exception cleanup chain.
pub(in crate::codegen::lower_inst) fn emit_link_operand_owners(
    ctx: &mut FunctionContext<'_>,
    values: &[crate::ir::ValueId],
) -> Result<()> {
    for value in values {
        let pointer = match ctx.load_value_to_result(*value)?.codegen_repr() {
            PhpType::Str => abi::string_result_regs(ctx.emitter).0,
            _ => abi::int_result_reg(ctx.emitter),
        };
        abi::emit_push_reg(ctx.emitter, pointer);
        let owner_address = abi::tertiary_scratch_reg(ctx.emitter);
        abi::emit_temporary_stack_address(ctx.emitter, owner_address, 0);
        abi::emit_push_call_operand_owner(ctx.emitter, owner_address, false);
    }
    Ok(())
}

/// Unlinks the owners `emit_link_operand_owners` linked, newest first, without releasing them.
pub(in crate::codegen::lower_inst) fn emit_unlink_operand_owners(ctx: &mut FunctionContext<'_>, count: usize) {
    for _ in 0..count {
        abi::emit_pop_call_operand_owner(ctx.emitter);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
}

/// Emits the inline tag test: the accepted tags fall through to `done`, everything else
/// (a null cell pointer, a nested cell, any refused tag) enters the cold path.
fn emit_hot_check(ctx: &mut FunctionContext<'_>, rule: Rule, cold: &str, done: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- hot path: read the boxed tag and accept the declared scalar inline --
            ctx.emitter.instruction("cbz x0, 1f");                              // a null cell pointer is PHP null: reject out of line
            ctx.emitter.instruction("ldr x9, [x0]");                            // read the boxed value's runtime tag
            match rule {
                Rule::Coercive { .. } => {
                    ctx.emitter.instruction("cmp x9, #3");                      // tags 0..3 are int, string, float and bool
                    ctx.emitter.instruction(&format!("b.ls {done}"));           // every scalar binds coercively
                }
                Rule::Strict { tag, int_widens } => {
                    ctx.emitter.instruction(&format!("cmp x9, #{tag}"));        // strict mode accepts the declared scalar tag
                    ctx.emitter.instruction(&format!("b.eq {done}"));           // the exact scalar binds unchanged
                    if int_widens {
                        ctx.emitter.instruction("cmp x9, #0");                  // strict float still accepts an int
                        ctx.emitter.instruction(&format!("b.eq {done}"));       // PHP widens the int to float
                    }
                }
            }
            // -- every refused shape leaves for the cold section --
            ctx.emitter.label("1");
            ctx.emitter.instruction(&format!("b {cold}"));                      // enter the out-of-line rejection path
        }
        Arch::X86_64 => {
            // -- hot path: read the boxed tag and accept the declared scalar inline --
            ctx.emitter.instruction("test rax, rax");                           // is the boxed cell pointer null?
            ctx.emitter.instruction(&format!("jz {cold}"));                     // a null cell pointer is PHP null: reject out of line
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // read the boxed value's runtime tag
            match rule {
                Rule::Coercive { .. } => {
                    ctx.emitter.instruction("cmp r10, 3");                      // tags 0..3 are int, string, float and bool
                    ctx.emitter.instruction(&format!("jbe {done}"));            // every scalar binds coercively
                }
                Rule::Strict { tag, int_widens } => {
                    ctx.emitter.instruction(&format!("cmp r10, {tag}"));        // strict mode accepts the declared scalar tag
                    ctx.emitter.instruction(&format!("je {done}"));             // the exact scalar binds unchanged
                    if int_widens {
                        ctx.emitter.instruction("test r10, r10");               // strict float still accepts an int
                        ctx.emitter.instruction(&format!("je {done}"));         // PHP widens the int to float
                    }
                }
            }
            // -- every refused shape leaves for the cold section --
            ctx.emitter.instruction(&format!("jmp {cold}"));                    // enter the out-of-line rejection path
        }
    }
}

/// Branches to `done` when the unboxed tag in the integer result register passes `rule`.
fn emit_peeled_accept(ctx: &mut FunctionContext<'_>, rule: Rule, done: &str) {
    // -- cold path: re-check the peeled tag, which a nested cell may have hidden --
    match ctx.emitter.target.arch {
        Arch::AArch64 => match rule {
            Rule::Coercive { .. } => {
                ctx.emitter.instruction("cmp x0, #3");                          // tags 0..3 are the PHP scalars
                ctx.emitter.instruction("b.hi 1f");                             // keep refused tags on the rejection path
                ctx.emitter.instruction(&format!("b {done}"));                  // a peeled scalar binds coercively
                ctx.emitter.label("1");
            }
            Rule::Strict { tag, int_widens } => {
                ctx.emitter.instruction(&format!("cmp x0, #{tag}"));            // compare the peeled tag with the declared scalar
                ctx.emitter.instruction("b.ne 1f");                             // keep other tags on the rejection path
                ctx.emitter.instruction(&format!("b {done}"));                  // the exact scalar binds unchanged
                ctx.emitter.label("1");
                if int_widens {
                    ctx.emitter.instruction("cbnz x0, 1f");                     // only an int widens to a strict float
                    ctx.emitter.instruction(&format!("b {done}"));              // PHP widens the int to float
                    ctx.emitter.label("1");
                }
            }
        },
        Arch::X86_64 => match rule {
            Rule::Coercive { .. } => {
                ctx.emitter.instruction("cmp rax, 3");                          // tags 0..3 are the PHP scalars
                ctx.emitter.instruction(&format!("jbe {done}"));                // a peeled scalar binds coercively
            }
            Rule::Strict { tag, int_widens } => {
                ctx.emitter.instruction(&format!("cmp rax, {tag}"));            // compare the peeled tag with the declared scalar
                ctx.emitter.instruction(&format!("je {done}"));                 // the exact scalar binds unchanged
                if int_widens {
                    ctx.emitter.instruction("test rax, rax");                   // only an int widens to a strict float
                    ctx.emitter.instruction(&format!("je {done}"));             // PHP widens the int to float
                }
            }
        },
    }
}

/// Emits the cold path: peel, re-check, `Stringable` acceptance, then build and throw.
#[allow(clippy::too_many_arguments)]
fn emit_cold_check(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: crate::ir::ValueId,
    rule: Rule,
    done: &str,
    prefix: &str,
    suffix: &str,
    releases: &[crate::ir::ValueId],
    complete: bool,
    null_binding: Option<&str>,
) -> Result<()> {
    let null_label = ctx.next_label("scalar_param_guard_null");
    // Only a builtin's argument uses this label: allocating it elsewhere would renumber the rest.
    let null_binding = null_binding.map(|message| (message, ctx.next_label("scalar_param_guard_null_bound")));
    let name_label = ctx.next_label("scalar_param_guard_name");
    // -- cold path: peel nested cells before deciding --
    ctx.load_value_to_result(value)?;
    emit_branch_if_null_cell(ctx, null_binding.as_ref().map_or(&null_label, |(_, null_bound)| null_bound));
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    if let Some((_, null_bound)) = &null_binding {
        super::enums::emit_mixed_tag_branch(ctx, abi::int_result_reg(ctx.emitter), 8, null_bound);
    }
    emit_peeled_accept(ctx, rule, done);
    if rule == (Rule::Coercive { string: true }) {
        // -- cold path: a Stringable object still binds to a coercive string --
        emit_tag_not_equal_branch(ctx, 6, &name_label);
        if ctx.module.required_runtime_features.eval_bridge {
            super::builtins::lower_eval_object_is_a(ctx, inst, value, "Stringable", false)?;
        } else if let Some((target_id, target_kind)) =
            super::objects::classify_named_target(ctx, "Stringable")
        {
            ctx.load_value_to_reg(value, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
            super::objects::emit_match_call(ctx, target_id, target_kind, "__rt_mixed_instanceof");
        } else {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cbz x0, 1f");                          // a non-Stringable object is rejected
                ctx.emitter.instruction(&format!("b {done}"));                  // a Stringable object binds to string
                ctx.emitter.label("1");
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // did the Stringable match succeed?
                ctx.emitter.instruction(&format!("jnz {done}"));                // a Stringable object binds to string
            }
        }
    }
    ctx.emitter.label(&name_label);
    emit_rejected_type_name(ctx, value, &null_label)?;
    emit_throw_with_name(ctx, prefix, suffix, releases, complete)?;
    if let Some((message, null_bound)) = &null_binding {
        // -- cold path: a builtin binds null after the deprecation, and the conversion that
        // follows the guard makes it "" or false --
        ctx.emitter.label(null_bound);
        emit_deprecated_null(ctx, inst, message);
        abi::emit_jump(ctx.emitter, done);
    }
    Ok(())
}

/// Branches to `target` when the cell pointer in the integer result register is null.
fn emit_branch_if_null_cell(ctx: &mut FunctionContext<'_>, target: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cbnz x0, 1f");                             // a real cell is unboxed below
            ctx.emitter.instruction(&format!("b {target}"));                    // a null cell pointer names PHP null
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // is the boxed cell pointer null?
            ctx.emitter.instruction(&format!("jz {target}"));                   // a null cell pointer names PHP null
        }
    }
}

/// Branches to `target` when the unboxed tag differs from `tag`.
fn emit_tag_not_equal_branch(ctx: &mut FunctionContext<'_>, tag: i64, target: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{tag}"));                // compare the peeled tag with this kind
            ctx.emitter.instruction("b.eq 1f");                                 // keep this kind on the current path
            ctx.emitter.instruction(&format!("b {target}"));                    // every other kind goes to the target
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {tag}"));                // compare the peeled tag with this kind
            ctx.emitter.instruction(&format!("jne {target}"));                  // every other kind goes to the target
        }
    }
}

/// Leaves PHP's name for the rejected value's type in the string result registers.
///
/// `null_label` is entered for a null cell pointer; every path meets at the end.
pub(in crate::codegen::lower_inst) fn emit_rejected_type_name(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    null_label: &str,
) -> Result<()> {
    let joined = ctx.next_label("scalar_param_guard_named");
    let object = ctx.next_label("scalar_param_guard_object");
    let boolean = ctx.next_label("scalar_param_guard_bool");
    let words: [(i64, &[u8]); 9] = [
        (0, b"int"), (1, b"string"), (2, b"float"), (4, b"array"), (5, b"array"),
        (8, b"null"), (9, b"resource"), (10, b"Closure"), (-1, b"object"),
    ];
    let word_labels: Vec<String> =
        words.iter().map(|_| ctx.next_label("scalar_param_guard_word")).collect();
    // -- message: dispatch on the rejected value's tag to PHP's type name --
    ctx.load_value_to_result(value)?;
    emit_branch_if_null_cell(ctx, null_label);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, abi::int_result_reg(ctx.emitter), 6, &object);
    super::enums::emit_mixed_tag_branch(ctx, abi::int_result_reg(ctx.emitter), 3, &boolean);
    for ((tag, _), label) in words.iter().zip(&word_labels) {
        if *tag >= 0 {
            super::enums::emit_mixed_tag_branch(ctx, abi::int_result_reg(ctx.emitter), *tag, label);
        }
    }
    abi::emit_jump(ctx.emitter, word_labels.last().expect("fallback word"));

    // -- message: an object is named by its runtime class --
    ctx.emitter.label(&object);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("mov x0, x1"),                 // expose the unboxed object pointer to the class lookup
        Arch::X86_64 => ctx.emitter.instruction("mov rax, rdi"),                // expose the unboxed object pointer to the class lookup
    }
    super::builtins::types::emit_dynamic_object_class_name(ctx, "get_class");
    abi::emit_jump(ctx.emitter, &joined);

    // -- message: a boolean is named by its value, true or false --
    ctx.emitter.label(&boolean);
    let (true_label, true_len) = ctx.data.add_string(b"true");
    let (false_label, false_len) = ctx.data.add_string(b"false");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cbz x1, 1f");                              // a zero boolean payload is PHP false
            abi::emit_symbol_address(ctx.emitter, ptr_reg, &true_label);
            abi::emit_load_int_immediate(ctx.emitter, len_reg, true_len as i64);
            abi::emit_jump(ctx.emitter, &joined);
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            let falsy = ctx.next_label("scalar_param_guard_false");
            ctx.emitter.instruction("test rdi, rdi");                           // inspect the unboxed boolean payload
            ctx.emitter.instruction(&format!("jz {falsy}"));                    // a zero boolean payload is PHP false
            abi::emit_symbol_address(ctx.emitter, ptr_reg, &true_label);
            abi::emit_load_int_immediate(ctx.emitter, len_reg, true_len as i64);
            abi::emit_jump(ctx.emitter, &joined);
            ctx.emitter.label(&falsy);
        }
    }
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &false_label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, false_len as i64);
    abi::emit_jump(ctx.emitter, &joined);

    ctx.emitter.label(null_label);
    emit_word(ctx, b"null");
    abi::emit_jump(ctx.emitter, &joined);
    for ((_, word), label) in words.iter().zip(&word_labels) {
        ctx.emitter.label(label);
        emit_word(ctx, word);
        abi::emit_jump(ctx.emitter, &joined);
    }
    ctx.emitter.label(&joined);
    Ok(())
}

/// Loads a static type word into the string result registers.
fn emit_word(ctx: &mut FunctionContext<'_>, word: &[u8]) {
    let (label, len) = ctx.data.add_string(word);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Throws `TypeError(prefix . <name in the string result registers> . suffix)`, first
/// releasing `releases`, the call's owned operands no cleanup root covers (the refused value
/// among them when it is one).
///
/// The operands are released BEFORE the message is built: a release can run a destructor that
/// throws, and that exception must not escape while an owned message sits on the native stack,
/// where nothing releases it. The type name does not depend on the operands (a type word, a
/// class-table name, or the bridge's own copy for an eval-declared class), so it survives the
/// release. Once the message is concatenated the name is freed: `__rt_heap_free_safe` frees
/// the bridge copy and ignores the static type words and class-table names. A `complete`
/// `prefix` is thrown as is: the name is only freed.
pub(in crate::codegen::lower_inst) fn emit_throw_with_name(
    ctx: &mut FunctionContext<'_>,
    prefix: &str,
    suffix: &str,
    releases: &[crate::ir::ValueId],
    complete: bool,
) -> Result<()> {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    let (second_ptr, second_len) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    // -- the type name waits on the stack while the unpublished owned operands are released --
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    for value in releases {
        // Lowering lists only owned temporaries, so a box is released unconditionally;
        // anything else (a converted string) takes the generic release.
        if matches!(ctx.value_php_type(*value)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            ctx.load_value_to_result(*value)?;
            abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        } else {
            super::ownership::release_value_if_owned(ctx, *value)?;
        }
    }
    if complete {
        // -- a complete message names no type: free the name and throw the message as is --
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        super::exceptions::emit_type_error(ctx, prefix);
        return Ok(());
    }
    // -- message: prefix . type name . suffix, persisted, then thrown as TypeError --
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &prefix_label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, prefix_len as i64);
    abi::emit_load_temporary_stack_slot(ctx.emitter, second_ptr, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, second_len, 8);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    super::enums::emit_concat_current_string_with_static_suffix(ctx, suffix);
    // -- the message no longer needs the name: free an eval bridge copy of it --
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 16);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    super::enums::emit_throw_type_error_from_string_result(ctx);
    Ok(())
}

/// Label of the module helper that binds a boxed argument to a coercive `int` parameter for a
/// descriptor invoker (see [`emit_invoker_numeric_param_helpers`]).
pub(in crate::codegen) const INVOKER_INT_PARAM_HELPER: &str = "__elephc_invoker_int_param";
/// Label of the module helper that binds a boxed argument to a coercive `float` parameter.
pub(in crate::codegen) const INVOKER_FLOAT_PARAM_HELPER: &str = "__elephc_invoker_float_param";

/// Emits, once per module, the coercive `int`/`float` conversions descriptor invokers call.
///
/// An invoker has no `FunctionContext`, so it cannot inline the numeric-string scan, the
/// precision deprecations or the range refusal the direct-call guard uses. These helpers are
/// that same code behind a plain call: the boxed argument pointer in the integer result
/// register; on return the converted value is in the integer (or float) result register and the
/// status register (`x1` / `rdx`) is 0, or 1 when PHP refuses the value (the caller builds the
/// `TypeError`, which needs the callee name only the invoker's descriptor knows).
pub(in crate::codegen) fn emit_invoker_numeric_param_helpers(ctx: &mut FunctionContext<'_>) {
    if ctx.shared.invoker_numeric_param_helpers {
        return;
    }
    ctx.shared.invoker_numeric_param_helpers = true;
    let scope = ctx.emitter.begin_out_of_line();
    emit_invoker_numeric_param_helper(ctx, Numeric::Int, INVOKER_INT_PARAM_HELPER);
    emit_invoker_numeric_param_helper(ctx, Numeric::Float, INVOKER_FLOAT_PARAM_HELPER);
    ctx.emitter.end_out_of_line(scope);
}

/// The register an invoker numeric helper reports its accept/refuse status in.
pub(in crate::codegen) fn invoker_numeric_status_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    }
}

/// Emits one coercive numeric binding helper (see [`emit_invoker_numeric_param_helpers`]).
fn emit_invoker_numeric_param_helper(ctx: &mut FunctionContext<'_>, target: Numeric, label: &str) {
    let refuse = ctx.next_label("invoker_numeric_param_refuse");
    let accept = ctx.next_label("invoker_numeric_param_accept");
    let int_label = ctx.next_label("invoker_numeric_param_int");
    let float_label = ctx.next_label("invoker_numeric_param_float");
    let string_label = ctx.next_label("invoker_numeric_param_string");
    let payload = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let tag = abi::int_result_reg(ctx.emitter);
    let status = invoker_numeric_status_reg(ctx.emitter.target.arch);
    ctx.emitter.blank();
    ctx.emitter.comment(&format!("invoker {} parameter binding", if target == Numeric::Int { "int" } else { "float" }));
    ctx.emitter.raw(".align 2");
    ctx.emitter.label_global(label);
    abi::emit_frame_prologue(ctx.emitter, 16);
    // -- peel the boxed argument and dispatch on its concrete tag --
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    super::enums::emit_mixed_tag_branch(ctx, tag, 0, &int_label);
    super::enums::emit_mixed_tag_branch(ctx, tag, 3, &int_label);
    super::enums::emit_mixed_tag_branch(ctx, tag, 2, &float_label);
    super::enums::emit_mixed_tag_branch(ctx, tag, 1, &string_label);
    abi::emit_jump(ctx.emitter, &refuse);

    // -- an int or bool payload binds directly (widened for float) --
    ctx.emitter.label(&int_label);
    super::enums::emit_move_reg(ctx, tag, payload);
    if target == Numeric::Float {
        emit_int_result_to_float(ctx);
    }
    abi::emit_jump(ctx.emitter, &accept);

    // -- a float binds to float, or to int after PHP's precision and range rules --
    ctx.emitter.label(&float_label);
    super::mixed_narrowing::emit_float_bits_to_float_result(ctx, payload);
    if target == Numeric::Int {
        super::builtins::strings::emit_float_result_int_coercion_diagnostics(ctx, &refuse);
    }
    abi::emit_jump(ctx.emitter, &accept);

    // -- only a fully numeric string binds --
    ctx.emitter.label(&string_label);
    match target {
        Numeric::Int => emit_string_to_int_parameter(ctx, &refuse),
        Numeric::Float => {
            let (string_ptr, _) = abi::string_result_regs(ctx.emitter);
            if string_ptr != payload {
                ctx.emitter.instruction(&format!("mov {string_ptr}, {payload}")); // move the unboxed string pointer into the numeric-scan input
            }
            abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbz x0, {refuse}"));      // a string that is not numeric as a whole is refused
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rax, rax");                   // did the numeric scan accept the whole string?
                    ctx.emitter.instruction(&format!("jz {refuse}"));           // a string that is not numeric as a whole is refused
                }
            }
        }
    }

    // -- report the verdict in the status register and return --
    ctx.emitter.label(&accept);
    abi::emit_load_int_immediate(ctx.emitter, status, 0);
    abi::emit_frame_restore(ctx.emitter, 16);
    abi::emit_return(ctx.emitter);
    ctx.emitter.label(&refuse);
    abi::emit_load_int_immediate(ctx.emitter, status, 1);
    abi::emit_frame_restore(ctx.emitter, 16);
    abi::emit_return(ctx.emitter);
}

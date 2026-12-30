//! Purpose:
//! Decides which typed mbstring calls are answered entirely by native runtime helpers, so
//! runtime-feature discovery and codegen agree on whether the shared mbstring bridge is used.
//!
//! Called from:
//! - `crate::ir_lower::program::runtime_features` while deriving optional runtime families.
//! - `crate::codegen::lower_inst::builtins::strings::mbstring` before selecting a fast path.
//!
//! Key details:
//! - `mb_check_encoding($string, 'UTF-8')` validates through `__rt_mb_strlen_utf8`, a leaf
//!   helper with no mbstring state, so such a call must not enable the bridge, its request
//!   lifecycle, or the per-literal identity hooks.
//! - Only canonical operands qualify: a subject already typed `string` and an encoding operand
//!   that is a constant `UTF-8`/`UTF8` spelling, possibly behind `Acquire` copies. Every other
//!   shape (arrays, nullable or coerced subjects, dynamic encodings, spread arguments) keeps the
//!   shared bridge and its PHP diagnostics.
//! - UTF-8 case mapping (`mb_strtolower()`, `mb_strtoupper()`, `mb_convert_case()`,
//!   `mb_stripos()`, `mb_strripos()`) runs on `__rt_mb_case_utf8` and `__rt_mb_stripos_utf8`.
//!   Unlike validation it depends on mbstring state: the default encoding and the substitute
//!   character. A case call is therefore native only in a program that starts with PHP's
//!   default settings and whose every other mbstring call is native too, because without the
//!   bridge nothing can change that state: `ini_set()`, `mb_internal_encoding()` and
//!   `mb_substitute_character()` all need it. [`case_call`] proves the call's own shape;
//!   the callers add the whole-program condition from the module's runtime features.

use elephc_core::value_model::PhpType;

use super::{Function, Immediate, Instruction, Module, Op, RuntimeArgumentLayout, RuntimeCallTarget, RuntimeFnId, ValueDef, ValueId};

/// Maximum `Acquire` copies followed back to the constant encoding operand.
const ACQUIRE_DEPTH: usize = 4;

/// A case-mapping call whose operands the native UTF-8 helpers accept as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCaseCall {
    /// `mb_strtolower()`, `mb_strtoupper()` or `mb_convert_case()` with this `MB_CASE_*` mode.
    Convert { mode: i64 },
    /// `mb_stripos()`, or `mb_strripos()` when `reverse` is set.
    Position { reverse: bool },
}

/// Returns how the native UTF-8 case helpers answer this call, when its operands allow it.
///
/// The subjects must already be typed `string`, the offset `int`, the `mb_convert_case()`
/// mode one of the eight constants, and the encoding omitted, a constant `null`, or a
/// constant `UTF-8`/`UTF8`. The raw-integer position targets the cast sink produces qualify
/// like the calls they replace. Whether the program may use the helpers at all is the
/// caller's question: see [`case_calls_can_be_native`].
pub fn case_call(module: &Module, function: &Function, inst: &Instruction) -> Option<NativeCaseCall> {
    if inst.op != Op::RuntimeCall {
        return None;
    }
    let target = match inst.immediate {
        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target))) => target,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target, arguments, .. }))
            if arguments != RuntimeArgumentLayout::IndexedArray => target,
        _ => return None,
    };
    let string = |index: usize| inst.operands.get(index)
        .is_some_and(|value| value_is_plain_string(function, *value));
    let utf8_or_default = |index: usize| inst.operands.get(index)
        .is_none_or(|value| const_is_null(function, *value) || const_string_is_utf8(module, function, *value));
    match target {
        RuntimeFnId::MbStrtolower | RuntimeFnId::MbStrtoupper => {
            let mode = if target == RuntimeFnId::MbStrtoupper { 0 } else { 1 };
            (matches!(inst.operands.len(), 1 | 2) && string(0) && utf8_or_default(1))
                .then_some(NativeCaseCall::Convert { mode })
        }
        RuntimeFnId::MbConvertCase => {
            let mode = const_int(function, *inst.operands.get(1)?).filter(|mode| (0..=7).contains(mode))?;
            (matches!(inst.operands.len(), 2 | 3) && string(0) && utf8_or_default(2))
                .then_some(NativeCaseCall::Convert { mode })
        }
        RuntimeFnId::MbStripos | RuntimeFnId::MbStriposInt
        | RuntimeFnId::MbStrripos | RuntimeFnId::MbStrriposInt => {
            let offset = inst.operands.get(2).is_none_or(|value| function.value(*value)
                .is_some_and(|metadata| metadata.php_type == PhpType::Int));
            let reverse = matches!(target, RuntimeFnId::MbStrripos | RuntimeFnId::MbStrriposInt);
            (matches!(inst.operands.len(), 2..=4) && string(0) && string(1) && offset && utf8_or_default(3))
                .then_some(NativeCaseCall::Position { reverse })
        }
        _ => None,
    }
}

/// Returns whether this compilation starts mbstring with PHP's defaults, so a program that
/// leaves the bridge out keeps UTF-8 as its internal encoding and `?` as its substitute
/// character for its whole run.
///
/// Any startup setting the bridge would receive rules the native helpers out, rather than
/// deciding setting by setting which ones they would honor.
pub fn case_calls_can_be_native() -> bool {
    elephc_core::mbstring_startup::arguments(&elephc_core::ini_overrides::ini_overrides())
        == vec![b"UTF-8".to_vec(); 3]
}

/// Returns whether this instruction is an `mb_check_encoding()` call answered natively.
pub fn check_encoding_is_native_utf8(module: &Module, function: &Function, inst: &Instruction) -> bool {
    let positional = match inst.immediate {
        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::MbCheckEncoding))) => true,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
            target: RuntimeFnId::MbCheckEncoding,
            arguments,
            ..
        })) => arguments != RuntimeArgumentLayout::IndexedArray,
        _ => false,
    };
    positional
        && inst.op == Op::RuntimeCall
        && inst.operands.len() == 2
        && value_is_plain_string(function, inst.operands[0])
        && value_is_plain_string(function, inst.operands[1])
        && const_string_is_utf8(module, function, inst.operands[1])
}

/// Returns whether a value is already a PHP string, so no coercion or diagnostic can run.
fn value_is_plain_string(function: &Function, value: ValueId) -> bool {
    function.value(value).is_some_and(|metadata| is_plain_string_type(&metadata.php_type))
}

/// Accepts `string` and unions whose every member is `string`.
fn is_plain_string_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Str => true,
        PhpType::Union(members) => !members.is_empty() && members.iter().all(is_plain_string_type),
        _ => false,
    }
}

/// Returns whether a value is a constant naming PHP's UTF-8 encoding.
pub fn const_string_is_utf8(module: &Module, function: &Function, value: ValueId) -> bool {
    const_string(module, function, value)
        .is_some_and(|encoding| encoding.eq_ignore_ascii_case("UTF-8") || encoding.eq_ignore_ascii_case("UTF8"))
}

/// Returns whether a value is the constant `null`, possibly behind `Acquire` copies.
fn const_is_null(function: &Function, value: ValueId) -> bool {
    const_instruction(function, value).is_some_and(|instruction| instruction.op == Op::ConstNull)
}

/// Returns a constant integer operand, possibly behind `Acquire` copies.
fn const_int(function: &Function, value: ValueId) -> Option<i64> {
    match const_instruction(function, value)? {
        Instruction { op: Op::ConstI64, immediate: Some(Immediate::I64(value)), .. } => Some(*value),
        _ => None,
    }
}

/// Follows a bounded chain of `Acquire` copies back to the instruction that defines a value.
fn const_instruction(function: &Function, value: ValueId) -> Option<&Instruction> {
    let mut value = value;
    for _ in 0..=ACQUIRE_DEPTH {
        let ValueDef::Instruction { inst, .. } = function.value(value)?.def else {
            return None;
        };
        let instruction = function.instruction(inst)?;
        if instruction.op != Op::Acquire || instruction.operands.len() != 1 {
            return Some(instruction);
        }
        value = instruction.operands[0];
    }
    None
}

/// Resolves a constant string operand through a bounded chain of `Acquire` copies.
fn const_string(module: &Module, function: &Function, value: ValueId) -> Option<String> {
    let mut value = value;
    for _ in 0..=ACQUIRE_DEPTH {
        let ValueDef::Instruction { inst, .. } = function.value(value)?.def else {
            return None;
        };
        let instruction = function.instruction(inst)?;
        match instruction.op {
            Op::Acquire if instruction.operands.len() == 1 => value = instruction.operands[0],
            Op::ConstStr => {
                let Some(Immediate::Data(data)) = instruction.immediate else {
                    return None;
                };
                let literal = module.data.strings.get(data.as_raw() as usize)?;
                return Some(elephc_chopper::syntax::names::literal_symbol_name(literal).unwrap_or_else(|| literal.clone()));
            }
            _ => return None,
        }
    }
    None
}

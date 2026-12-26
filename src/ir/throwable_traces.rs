//! Purpose:
//! Answers whether a program can read the stack trace a Throwable records when it is created.
//!
//! Called from:
//! - `crate::ir_passes::inline` and `crate::ir_passes::tail_call`, which must keep the frames
//!   such a trace lists.
//! - `crate::codegen::frame`, which must publish the readers that render those frames.
//!
//! Key details:
//! - `getTrace()`, `getTraceAsString()` and `__toString()` return the recorded trace, so it is program output:
//!   it must not depend on `--ir-opt` or on whether the program contains a `throw`.
//! - Only a program that can read a trace pays for it. One that throws but never converts a
//!   Throwable to a string keeps inlining its guards; there the trace reaches nothing but the
//!   uncaught report.

use super::{
    CoreBuiltinOp, Effects, Function, Immediate, InstId, Instruction, IrType, LocalSlotId, Module, Op,
    RuntimeCallTarget, RuntimeFnId, Terminator, ValueId,
};
use crate::names::php_symbol_key;
use crate::types::PhpType;

impl Module {
    /// Returns whether the module can turn a Throwable, and so its recorded trace, into a string.
    ///
    /// A conversion of a statically unknown value counts only when the module can hold a
    /// Throwable at all: it catches one, registers an exception handler, or uses a new one for
    /// something other than throwing it.
    pub(crate) fn reads_throwable_traces(&self) -> bool {
        let mut converts_unknown = false;
        let mut holds_throwable = false;
        for function in self.function_bodies().filter(|function| !is_builtin_body(function)) {
            for inst in &function.instructions {
                if calls_trace_method(self, inst) {
                    return true;
                }
                match converted_operand(self, function, inst) {
                    Some(Conversion::Throwable) => return true,
                    Some(Conversion::Unknown) => converts_unknown = true,
                    None => {}
                }
                converts_unknown |= names_builtin_callable(self, inst);
                holds_throwable |= inst.op == Op::CatchBind
                    || registers_exception_handler(inst)
                    || keeps_new_throwable(self, function, inst);
            }
        }
        converts_unknown && holds_throwable
    }
}

impl Module {
    /// Returns whether the module names `getTrace()`, so exceptions must keep their frames as
    /// arrays and not only as text.
    pub(crate) fn reads_throwable_frames(&self) -> bool {
        self.function_bodies()
            .filter(|function| !is_builtin_body(function))
            .flat_map(|function| &function.instructions)
            .any(|inst| names_method(self, inst, &["gettrace"]))
    }
}

impl Function {
    /// Returns whether a Throwable can be created or raised while this body's frame is live.
    pub(crate) fn can_raise_throwable(&self) -> bool {
        self.can_raise_throwable_except(|_| false)
    }

    /// Like [`Function::can_raise_throwable`], ignoring the instructions `ignored` selects, whose
    /// own ability to raise the caller has established separately.
    pub(crate) fn can_raise_throwable_except(&self, ignored: impl Fn(InstId) -> bool) -> bool {
        self.instructions
            .iter()
            .enumerate()
            .filter(|(index, _)| !ignored(InstId::from_raw(*index as u32)))
            .any(|(_, inst)| inst.op == Op::ObjectNew || inst.effects.contains(Effects::MAY_THROW))
            || self
                .blocks
                .iter()
                .any(|block| matches!(block.terminator, Some(Terminator::Throw { .. })))
    }
}

/// Returns whether a body belongs to the builtin Throwable classes every module carries.
fn is_builtin_body(function: &Function) -> bool {
    function
        .name
        .rsplit_once("::")
        .is_some_and(|(class, _)| matches!(class, "Exception" | "Error"))
}

/// What a string conversion is statically known to convert.
enum Conversion {
    /// An object whose class or interface is a Throwable.
    Throwable,
    /// A value that may hold any object.
    Unknown,
}

/// Recognizes an instruction that calls a method returning trace text, or that names one for a
/// later indirect call.
///
/// A callable reaches the builtin body without a method call of its own, so its creation counts
/// (`$e->__toString(...)`), and so does the bare method name an array callable holds
/// (`[$e, 'getTraceAsString']`). A string that only looks like one merely keeps more frames.
fn calls_trace_method(module: &Module, inst: &Instruction) -> bool {
    names_method(module, inst, &["gettraceasstring", "__tostring", "gettrace"])
}

/// Returns whether an instruction calls, or names for a later call, one of `methods` (lowercase).
fn names_method(module: &Module, inst: &Instruction, methods: &[&str]) -> bool {
    let Some(Immediate::Data(id) | Immediate::ProfiledData { data: id, .. }) = inst.immediate else {
        return false;
    };
    matches!(
        inst.op,
        Op::MethodCall | Op::NullsafeMethodCall | Op::FirstClassCallableNew
            | Op::CallableValueNew | Op::CallableArrayNew | Op::ConstStr
    ) && module.data.strings.get(id.as_raw() as usize).is_some_and(|name| {
        let method = name.rsplit_once("::").map_or(name.as_str(), |(_, method)| method);
        methods.contains(&php_symbol_key(method).as_str())
    })
}

/// Returns whether `inst` makes a callable out of a builtin function (`array_map('strval', ...)`,
/// `sprintf(...)`), which may convert whatever it is later called with to a string.
fn names_builtin_callable(module: &Module, inst: &Instruction) -> bool {
    let (Op::FirstClassCallableNew | Op::CallableValueNew,
        Some(Immediate::Data(id) | Immediate::ProfiledData { data: id, .. })) =
        (inst.op, inst.immediate.as_ref())
    else {
        return false;
    };
    module.data.strings.get(id.as_raw() as usize).is_some_and(|name| {
        crate::builtins::registry::lookup(&php_symbol_key(name.trim_start_matches('\\'))).is_some()
    })
}

/// Recognizes the formatting calls that write their text and return its length: `%s` converts an
/// argument although the result is not a string.
fn prints_formatted_text(inst: &Instruction) -> bool {
    matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(
            RuntimeCallTarget::Function(target) | RuntimeCallTarget::ProfiledFunction { target, .. }
        )) if matches!(
            target,
            RuntimeFnId::Printf | RuntimeFnId::Vprintf | RuntimeFnId::Fprintf | RuntimeFnId::Vfprintf
        )
    )
}

/// Classifies the most revealing operand of an instruction that converts values to strings.
fn converted_operand(module: &Module, function: &Function, inst: &Instruction) -> Option<Conversion> {
    let converts = matches!(
        inst.op,
        Op::EchoValue | Op::PrintValue | Op::MixedCastString
    ) || (inst.op == Op::RuntimeCall
        && (inst.result_php_type.codegen_repr() == PhpType::Str || prints_formatted_text(inst)))
        || (inst.op == Op::Cast && inst.immediate == Some(Immediate::CastTarget(IrType::Str)));
    if !converts {
        return None;
    }
    let mut unknown = false;
    for operand in &inst.operands {
        match function.value(*operand).map(|value| value.php_type.codegen_repr()) {
            Some(PhpType::Object(name)) if is_throwable(module, &name) => {
                return Some(Conversion::Throwable);
            }
            Some(PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False
                | PhpType::Void) | None => {}
            Some(_) => unknown = true,
        }
    }
    unknown.then_some(Conversion::Unknown)
}

/// Recognizes `set_exception_handler()`, whose callback receives uncaught Throwables.
fn registers_exception_handler(inst: &Instruction) -> bool {
    inst.op == Op::CoreBuiltin
        && matches!(inst.immediate, Some(Immediate::I64(id))
            if CoreBuiltinOp::from_i64(id) == Some(CoreBuiltinOp::SetExceptionHandler))
}

/// Returns whether `inst` creates a Throwable that is used for something other than a `throw`.
/// A class named at run time may be a Throwable, and its new object is always kept.
fn keeps_new_throwable(module: &Module, function: &Function, inst: &Instruction) -> bool {
    if matches!(inst.op, Op::DynamicObjectNew | Op::DynamicObjectNewMixed) {
        return true;
    }
    let (Op::ObjectNew, Some(Immediate::Data(id)), Some(created)) =
        (inst.op, inst.immediate.as_ref(), inst.result)
    else {
        return false;
    };
    module
        .data
        .class_names
        .get(id.as_raw() as usize)
        .is_some_and(|name| is_throwable(module, name))
        && !is_only_thrown(function, created)
}

/// Returns whether every use of `created` is a `throw` terminator.
///
/// Lowering parks a new object in an owner slot while the expression completes; a slot that is
/// only written and retired never hands the object to anything else.
fn is_only_thrown(function: &Function, created: ValueId) -> bool {
    let parks = |inst: &Instruction| {
        matches!(inst.immediate, Some(Immediate::LocalSlot(slot))
            if inst.op == Op::StoreLocal && slot_is_only_an_owner(function, slot))
    };
    function.instructions.iter().all(|inst| !inst.operands.contains(&created) || parks(inst))
        && function.blocks.iter().filter_map(|block| block.terminator.as_ref()).all(|terminator| {
            matches!(terminator, Terminator::Throw { .. }) || !terminator.used_values().contains(&created)
        })
}

/// Returns whether a local slot is written and retired but never read.
fn slot_is_only_an_owner(function: &Function, slot: LocalSlotId) -> bool {
    function
        .instructions
        .iter()
        .filter(|inst| inst.immediate == Some(Immediate::LocalSlot(slot)))
        .all(|inst| {
            matches!(
                inst.op,
                Op::StoreLocal
                    | Op::PushCallOperandOwner
                    | Op::PopCallOperandOwner
                    | Op::ReleaseLocalSlot
                    | Op::UnsetLocal
            )
        })
}

/// Returns whether a class or interface name denotes a Throwable type.
fn is_throwable(module: &Module, name: &str) -> bool {
    let mut current = name.trim_start_matches('\\');
    for _ in 0..=module.class_infos.len() {
        if matches!(current, "Exception" | "Error" | "Throwable") {
            return true;
        }
        match module.class_infos.get(current).and_then(|info| info.parent.as_deref()) {
            Some(parent) => current = parent,
            None => break,
        }
    }
    interface_extends_throwable(module, current, module.interface_infos.len())
}

/// Walks an interface's parents, bounded by the number of declared interfaces.
fn interface_extends_throwable(module: &Module, name: &str, fuel: usize) -> bool {
    name == "Throwable"
        || fuel > 0
            && module.interface_infos.get(name).is_some_and(|info| {
                info.parents
                    .iter()
                    .any(|parent| interface_extends_throwable(module, parent, fuel - 1))
            })
}

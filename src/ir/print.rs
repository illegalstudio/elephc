//! Purpose:
//! Prints deterministic textual EIR for modules and functions.
//!
//! Called from:
//! - Phase 02 tests and future `--emit-ir` diagnostics.
//!
//! Key details:
//! - Printer output is intentionally one-way; there is no textual IR parser in
//!   the v0.24.x implementation track.

use std::fmt::Write;

use crate::ir::block::{SwitchCase, Terminator};
use crate::ir::function::Function;
use crate::ir::instr::{Immediate, Instruction, IntBoundary};
use crate::ir::module::{DataPool, Module};
use crate::ir::value::{Ownership, ValueId};

/// Prints a complete module in deterministic textual EIR format.
pub fn print_module(module: &Module) -> String {
    let mut bytes = Vec::new();
    write_module(module, &mut bytes).expect("writing to a Vec cannot fail");
    String::from_utf8(bytes).expect("EIR text is UTF-8")
}

/// Writes a complete module in the textual EIR format of [`print_module`], one function at a time.
///
/// Only one function's text is alive at once, so printing a framework-scale module does not
/// build its whole (multi-gigabyte) text in memory before the first byte is written.
pub fn write_module(module: &Module, sink: &mut dyn std::io::Write) -> std::io::Result<()> {
    let mut out = String::new();
    let _ = writeln!(out, "module target={} {{", module.target);
    if let Some(catalog) = module.source_catalog() {
        out.push_str("  sources {\n");
        for (id, source) in catalog.iter() {
            let _ = writeln!(out, "    source[{}] = {:?}", id.as_raw(), source.canonical_path);
        }
        out.push_str("  }\n");
    }
    print_data_pool(&mut out, &module.data);
    sink.write_all(out.as_bytes())?;
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        out.clear();
        print_function_into(&mut out, function, &module.data);
        sink.write_all(out.as_bytes())?;
    }
    sink.write_all(b"}\n")
}

/// Prints one function with an empty data pool context.
pub fn print_function(function: &Function) -> String {
    let mut out = String::new();
    print_function_into(&mut out, function, &DataPool::default());
    out
}

/// Prints data-pool literals and symbol names when present.
fn print_data_pool(out: &mut String, data: &DataPool) {
    if data.strings.is_empty()
        && data.float_literals.is_empty()
        && data.global_names.is_empty()
        && data.function_names.is_empty()
        && data.class_names.is_empty()
    {
        return;
    }
    out.push_str("  data {\n");
    for (idx, value) in data.strings.iter().enumerate() {
        let _ = writeln!(out, "    str[{}] = {:?}", idx, value);
    }
    for (idx, value) in data.float_literals.iter().enumerate() {
        let _ = writeln!(out, "    float[{}] = {:?}", idx, value);
    }
    for (idx, value) in data.global_names.iter().enumerate() {
        let _ = writeln!(out, "    global[{}] = {:?}", idx, value);
    }
    for (idx, value) in data.function_names.iter().enumerate() {
        let _ = writeln!(out, "    function[{}] = {:?}", idx, value);
    }
    for (idx, value) in data.class_names.iter().enumerate() {
        let _ = writeln!(out, "    class[{}] = {:?}", idx, value);
    }
    out.push_str("  }\n");
}

/// Prints a function body into an existing module buffer.
fn print_function_into(out: &mut String, function: &Function, data: &DataPool) {
    let _ = write!(out, "\n  function {}(", function.name);
    for (idx, param) in function.params.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(
            out,
            "{}: {} php={}",
            param.name,
            param.ir_type.as_eir(),
            param.php_type
        );
    }
    let _ = write!(out, ") -> {}", function.return_type.as_eir());
    let flags = function_flags(function);
    if !flags.is_empty() {
        let _ = write!(out, " flags({})", flags.join(", "));
    }
    out.push_str(" {\n");
    for block in &function.blocks {
        let _ = write!(out, "    {}", block.name);
        if !block.params.is_empty() {
            out.push('(');
            for (idx, param) in block.params.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                print_value_signature(out, function, *param);
            }
            out.push(')');
        }
        out.push_str(":\n");
        for inst_id in &block.instructions {
            let inst = &function.instructions[inst_id.as_raw() as usize];
            print_instruction(out, function, data, inst);
        }
        out.push_str("      ");
        match &block.terminator {
            Some(term) => print_terminator(out, term),
            None => out.push_str("<missing terminator>"),
        }
        out.push('\n');
    }
    out.push_str("  }\n");
}

/// Prints one instruction line.
fn print_instruction(out: &mut String, function: &Function, data: &DataPool, inst: &Instruction) {
    out.push_str("      ");
    if let Some(result) = inst.result {
        print_value_signature(out, function, result);
        out.push_str(" = ");
    }
    out.push_str(inst.op.name());
    for operand in &inst.operands {
        let _ = write!(out, " v{}", operand.as_raw());
    }
    if let Some(immediate) = &inst.immediate {
        print_immediate(out, data, immediate);
    }
    if !inst.effects.is_empty() {
        let _ = write!(out, " ; effects: {}", inst.effects.names().join(", "));
    }
    if let Some(span) = inst.span {
        let _ = write!(out, " ; span: {}:{}", span.line, span.col);
    }
    if let Some(origin) = inst.origin {
        let _ = write!(out, " ; origin: {}", origin.name());
    }
    out.push('\n');
}

/// Prints a value's textual signature.
fn print_value_signature(out: &mut String, function: &Function, value: ValueId) {
    let value_ref = &function.values[value.as_raw() as usize];
    let _ = write!(
        out,
        "v{}: {} php={}",
        value.as_raw(),
        value_ref.ir_type.as_eir(),
        value_ref.php_type
    );
    if value_ref.ownership != Ownership::NonHeap {
        let _ = write!(out, " own={}", value_ref.ownership.as_eir());
    }
}

/// Prints an immediate operand in stable textual form.
fn print_immediate(out: &mut String, data: &DataPool, immediate: &Immediate) {
    match immediate {
        Immediate::I64(value) => {
            let _ = write!(out, " {}", value);
        }
        Immediate::F64(value) => {
            let _ = write!(out, " {}", value);
        }
        Immediate::Bool(value) => {
            let _ = write!(out, " {}", if *value { "true" } else { "false" });
        }
        Immediate::FloatKeyDiagnostic => {
            let _ = write!(out, " float_key_diagnostic");
        }
        Immediate::StringOffsetCast => {
            let _ = write!(out, " string_offset_cast");
        }
        Immediate::PropNotUnset(data) => {
            let _ = write!(out, " prop_not_unset data[{}]", data.as_raw());
        }
        Immediate::MagicSetUnsetSlot => {
            let _ = write!(out, " magic_set_unset_slot");
        }
        Immediate::ArithmeticOperandChecked(data) => {
            let _ = write!(out, " arithmetic_operand_checked data[{}]", data.as_raw());
        }
        Immediate::ArithmeticOperand => {
            let _ = write!(out, " arithmetic_operand");
        }
        Immediate::ImplicitIntCast => {
            let _ = write!(out, " implicit_int_cast");
        }
        Immediate::WeakFloatToInt => {
            let _ = write!(out, " weak_float_to_int");
        }
        Immediate::InPlacePropertyWrite => {
            let _ = write!(out, " in_place_property_write");
        }
        Immediate::PromotableArray => {
            let _ = write!(out, " promotable_array");
        }
        Immediate::ReflectionConstruction => {
            let _ = write!(out, " reflection_construction");
        }
        Immediate::DeclaredCallableNames => {
            let _ = write!(out, " declared_callable_names");
        }
        Immediate::DeclaredCallableFactory(dynamic) => {
            let _ = write!(out, " declared_callable_factory {}", dynamic);
        }
        Immediate::Data(id) => {
            let _ = write!(out, " data[{}]", id.as_raw());
        }
        Immediate::Source(id) => {
            let _ = write!(out, " source[{}]", id.as_raw());
        }
        Immediate::IncludeFrame(frame) => {
            let _ = write!(
                out,
                " include_frame[{}:{}:slot{}]",
                frame.source.as_raw(),
                if frame.required { "require_once" } else { "include_once" },
                frame.slot
            );
        }
        Immediate::ClassLikeActivation(activation) => {
            let _ = write!(out, " declaration[{}:{}:{}:{:?}:data[{}]]",
                activation.source.as_raw(), activation.site.line, activation.site.col,
                activation.kind, activation.name.as_raw());
            if activation.starts_inactive { out.push_str(" inactive"); }
        }
        Immediate::UnresolvedSource(path) => {
            let _ = write!(out, " unresolved_source[{:?}]", path);
        }
        Immediate::NominalObject { target, boundary } => {
            let _ = write!(
                out,
                " nominal_object[{}:{:?}]",
                target.as_raw(),
                boundary
            );
        }
        Immediate::LocalSlot(id) => {
            let _ = write!(out, " slot[{}]", id.as_raw());
        }
        Immediate::LocalSlotPair { first, second } => {
            let _ = write!(out, " slots[{},{}]", first.as_raw(), second.as_raw());
        }
        Immediate::PropertyRefCell {
            first,
            second,
            suffix_and_type,
        } => {
            let _ = write!(
                out,
                " property_ref[{},{}] data[{}] type_code={}",
                first.as_raw(),
                second.as_raw(),
                *suffix_and_type & ((1 << 28) - 1),
                *suffix_and_type >> 28
            );
        }
        Immediate::GlobalName(id) => {
            let value = data
                .global_names
                .get(id.as_raw() as usize)
                .map(String::as_str)
                .unwrap_or("<unknown>");
            let _ = write!(out, " global[{}:{:?}]", id.as_raw(), value);
        }
        Immediate::FunctionRef(id) => {
            let _ = write!(out, " function#{}", id.as_raw());
        }
        Immediate::BuiltinRef(id) => {
            let _ = write!(out, " builtin#{}", id.0);
        }
        Immediate::RuntimeRef(id) => {
            let _ = write!(out, " runtime#{}", id.0);
        }
        Immediate::ProfiledData { data: id, strict_php } => {
            let _ = write!(
                out,
                " data#{} profile={}",
                id.as_raw(),
                if *strict_php { "strict-php" } else { "elephc" }
            );
        }
        Immediate::RuntimeCall(target) => {
            let _ = write!(out, " runtime.{}", target.as_eir());
            if let crate::ir::RuntimeCallTarget::ReferencePropertyCoerce { class_id, slot, is_static } = target {
                let _ = write!(out, " class={class_id} slot={slot} static={is_static}");
            }
            if let crate::ir::RuntimeCallTarget::ProfiledFunction { target, strict_types, arguments, .. } = target {
                if *arguments == crate::ir::RuntimeArgumentLayout::IndexedArray {
                    let _ = write!(out, " arguments=indexed-array");
                }
                if target.uses_mbstring_runtime() {
                    let mode = match strict_types { Some(true) => "1", Some(false) => "0", None => "caller" };
                    let _ = write!(out, " strict_types={mode}");
                }
            }
        }
        Immediate::ExternRef(id) => {
            let _ = write!(out, " extern#{}", id);
        }
        Immediate::ClassRef(id) => {
            let _ = write!(out, " class#{}", id);
        }
        Immediate::ClosureBindScope(class) => match class {
            Some(id) => { let _ = write!(out, " scope=class#{}", id); }
            None => out.push_str(" scope=global"),
        },
        Immediate::ClosureBindObjectScope(class) => match class {
            Some(id) => { let _ = write!(out, " scope=object(class#{})", id); }
            None => out.push_str(" scope=object"),
        },
        Immediate::EnumCaseRef { enum_id, case_id } => {
            let _ = write!(out, " enum#{}::case#{}", enum_id, case_id);
        }
        Immediate::MethodRef { class, method } => {
            let _ = write!(out, " method#{}::{}", class, method);
        }
        Immediate::PropertyRef { class, property } => {
            let _ = write!(out, " property#{}::{}", class, property);
        }
        Immediate::ReflectionPropertyRef { class, property } => {
            let _ = write!(out, " reflection-property#{}::{}", class, property);
        }
        Immediate::FieldRef { layout, field } => {
            let _ = write!(out, " field#{}::{}", layout, field);
        }
        Immediate::FunctionVariantRef { group, variant } => {
            let _ = write!(out, " variant#{}::{}", group, variant);
        }
        Immediate::HeapKind(kind) => {
            let _ = write!(out, " {}", kind.as_eir());
        }
        Immediate::MixedTag(tag) => {
            let _ = write!(out, " tag#{}", tag);
        }
        Immediate::TypePredicate(predicate) => {
            let _ = write!(out, " {}", predicate.as_eir());
        }
        Immediate::MixedNumericOp(op) => {
            let _ = write!(out, " {}", op.as_eir());
        }
        Immediate::IntBoundary(boundary) => write_int_boundary(out, *boundary),
        Immediate::CheckedNumericChain(chain) => {
            let ops = chain
                .operations()
                .iter()
                .map(|op| op.as_eir())
                .collect::<Vec<_>>()
                .join(",");
            let _ = write!(out, " [{}]", ops);
            if let Some(boundary) = chain.boundary() {
                write_int_boundary(out, boundary);
            }
        }
        Immediate::CmpPredicate(predicate) => {
            let _ = write!(out, " {:?}", predicate);
        }
        Immediate::CastTarget(target) => {
            let _ = write!(out, " {}", target.as_eir());
        }
        Immediate::TypeName(id) => {
            let _ = write!(out, " type_name[{}]", id.as_raw());
        }
        Immediate::ParameterType { name, strict_types } => {
            let _ = write!(
                out,
                " parameter_type[{}] strict_types={}",
                name.as_raw(),
                strict_types
            );
        }
        Immediate::Capacity(capacity) => {
            let _ = write!(out, " capacity={}", capacity);
        }
        Immediate::WidthBytes(width) => {
            let _ = write!(out, " width={}", width);
        }
        Immediate::PropertyFetchMode(mode) => {
            let _ = write!(out, " fetch={}", mode.as_eir());
        }
        Immediate::IterStart(metadata) => {
            let _ = write!(
                out,
                " by_ref={} state=slot[{}]",
                if metadata.is_by_ref() { "true" } else { "false" },
                metadata.state().as_raw(),
            );
            if let Some(slot) = metadata.owner() {
                let _ = write!(out, " owner=slot[{}]", slot.as_raw());
            }
            if let Some(slot) = metadata.origin() {
                let _ = write!(out, " origin=slot[{}]", slot.as_raw());
            }
        }
    }
}

/// Prints one terminator line.
/// Prints a declared-`int` binding as ` throws data[N]`, then its mode.
fn write_int_boundary(out: &mut String, boundary: IntBoundary) {
    let mode = if boundary.strict { "strict" } else { "coercive" };
    let _ = write!(out, " throws data[{}] {mode}", boundary.message.as_raw());
}

fn print_terminator(out: &mut String, term: &Terminator) {
    match term {
        Terminator::Br { target, args } => {
            let _ = write!(out, "br bb{}", target.as_raw());
            print_args(out, args);
        }
        Terminator::CondBr {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            let _ = write!(out, "cond_br v{}, bb{}", cond.as_raw(), then_target.as_raw());
            print_args(out, then_args);
            let _ = write!(out, ", bb{}", else_target.as_raw());
            print_args(out, else_args);
        }
        Terminator::Switch {
            scrutinee,
            cases,
            default,
            default_args,
        } => {
            let _ = write!(out, "switch v{} [", scrutinee.as_raw());
            for (idx, case) in cases.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                print_switch_case(out, case);
            }
            if !cases.is_empty() {
                out.push_str(", ");
            }
            let _ = write!(out, "default => bb{}", default.as_raw());
            print_args(out, default_args);
            out.push(']');
        }
        Terminator::Return { value: Some(value) } => {
            let _ = write!(out, "return v{}", value.as_raw());
        }
        Terminator::Return { value: None } => out.push_str("return"),
        Terminator::Throw { value } => {
            let _ = write!(out, "throw v{}", value.as_raw());
        }
        Terminator::Fatal { message } => {
            let _ = write!(out, "fatal data[{}]", message.as_raw());
        }
        Terminator::GeneratorSuspend {
            key,
            value,
            resume,
            resume_args,
        } => {
            out.push_str("generator_suspend");
            if let Some(key) = key {
                let _ = write!(out, " key=v{}", key.as_raw());
            }
            if let Some(value) = value {
                let _ = write!(out, " value=v{}", value.as_raw());
            }
            let _ = write!(out, " resume=bb{}", resume.as_raw());
            print_args(out, resume_args);
        }
        Terminator::Unreachable => out.push_str("unreachable"),
    }
}

/// Prints one switch case edge.
fn print_switch_case(out: &mut String, case: &SwitchCase) {
    let _ = write!(out, "{} => bb{}", case.value, case.target.as_raw());
    print_args(out, &case.args);
}

/// Prints a parenthesized argument list when non-empty.
fn print_args(out: &mut String, args: &[ValueId]) {
    if args.is_empty() {
        return;
    }
    out.push('(');
    for (idx, arg) in args.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "v{}", arg.as_raw());
    }
    out.push(')');
}

/// Returns deterministic textual flag names for a function.
fn function_flags(function: &Function) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if function.flags.is_main {
        flags.push("main");
    }
    if function.flags.is_method {
        flags.push("method");
    }
    if function.flags.is_closure {
        flags.push("closure");
    }
    if function.flags.is_generator {
        flags.push("generator");
    }
    if function.flags.is_fiber_wrapper {
        flags.push("fiber_wrapper");
    }
    if function.flags.is_callback_wrapper {
        flags.push("callback_wrapper");
    }
    if function.flags.is_runtime_callable_invoker {
        flags.push("runtime_callable_invoker");
    }
    if function.flags.is_static {
        flags.push("static");
    }
    flags
}

#[cfg(test)]
mod iter_start_immediate_tests {
    use super::*;
    use crate::ir::{IterStartMetadata, LocalSlotId};

    /// Prints one `IterStart` immediate with the default data pool.
    fn printed(by_ref: bool, owner: Option<u32>, origin: Option<u32>) -> String {
        let mut out = String::new();
        print_immediate(
            &mut out,
            &DataPool::default(),
            &Immediate::IterStart(IterStartMetadata::new(
                LocalSlotId::from_raw(1),
                by_ref,
                owner.map(LocalSlotId::from_raw),
                origin.map(LocalSlotId::from_raw),
            )),
        );
        out
    }

    /// The origin slot has to appear in the textual format, or EIR dumps hide the reload source.
    #[test]
    fn iter_start_prints_its_origin_slot() {
        assert_eq!(
            printed(true, None, Some(4)),
            " by_ref=true state=slot[1] origin=slot[4]"
        );
    }

    /// Owner and origin print side by side and in a stable order.
    #[test]
    fn iter_start_prints_owner_and_origin_together() {
        assert_eq!(
            printed(true, Some(2), Some(4)),
            " by_ref=true state=slot[1] owner=slot[2] origin=slot[4]"
        );
    }

    /// An absent origin still prints the mandatory iterator-state slot.
    #[test]
    fn iter_start_without_origin_is_unchanged() {
        assert_eq!(printed(false, None, None), " by_ref=false state=slot[1]");
        assert_eq!(
            printed(false, Some(2), None),
            " by_ref=false state=slot[1] owner=slot[2]"
        );
    }
}

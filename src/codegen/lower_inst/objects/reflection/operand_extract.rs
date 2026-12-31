//! Purpose:
//! Empty metadata and constant Reflection operand extraction.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Returns empty Reflection metadata for unsupported dynamic constructor operands.
pub(super) fn empty_reflection_metadata() -> ReflectionOwnerMetadata {
    ReflectionOwnerMetadata {
        rendered_to_string: None,
        reflected_name: None,
        attr_names: Vec::new(),
        attr_args: Vec::new(),
        interface_names: Vec::new(),
        trait_names: Vec::new(),
        trait_aliases: Vec::new(),
        parent_names: Vec::new(),
        method_names: Vec::new(),
        property_names: Vec::new(),
        constant_names: Vec::new(),
        constant_members: Vec::new(),
        default_property_members: Vec::new(),
        constant_reflection_members: Vec::new(),
        enum_case_members: Vec::new(),
        method_members: Vec::new(),
        property_members: Vec::new(),
        property_hook_members: Vec::new(),
        constructor_member: None,
        parent_class_name: None,
        constant_value: None,
        backing_value: None,
        is_enum_case: false,
        parameter_members: Vec::new(),
        type_metadata: None,
        property_default_value: None,
        required_parameter_count: 0,
        is_deprecated: false,
        is_generator: false,
        returns_reference: false,
        prototype_member: None,
        is_final: false,
        is_abstract: false,
        is_interface: false,
        is_trait: false,
        is_enum: false,
        is_readonly: false,
        is_anonymous: false,
        is_instantiable: false,
        is_cloneable: false,
        is_iterable: false,
        modifiers: 0,
        member_flags: ReflectionMemberFlags::default(),
    }
}

/// Extracts a constant string or class-name operand from an EIR value.
pub(super) fn const_string_or_class_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    owner: &str,
) -> Result<String> {
    const_data_operand(ctx, value, owner, true)
}

/// Extracts a constant string operand from an EIR value.
pub(super) fn const_required_string_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    owner: &str,
) -> Result<String> {
    const_data_operand(ctx, value, owner, false)
}

/// `const_string_or_class_operand` for constructor operands that may be runtime values
/// (e.g. a spread `...$args` in an inherited prelude body): non-literals yield `Ok(None)`
/// so the caller can fall back to empty metadata instead of rejecting the module.
pub(super) fn const_string_or_class_operand_opt(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<String>> {
    const_data_operand_opt(ctx, value, true)
}

/// `const_required_string_operand` variant that yields `Ok(None)` on non-literal operands.
pub(super) fn const_required_string_operand_opt(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<String>> {
    const_data_operand_opt(ctx, value, false)
}

/// Extracts a constant ReflectionParameter name or offset selector from EIR.
pub(super) fn const_parameter_selector_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<ReflectionParameterSelector> {
    const_parameter_selector_operand_opt(ctx, value)?.ok_or_else(|| {
        CodegenIrError::unsupported(
            "ReflectionParameter constructor with non-literal parameter selector",
        )
    })
}

/// `const_parameter_selector_operand` variant that yields `Ok(None)` on non-literal
/// operands (e.g. a spread in an inherited prelude body).
pub(super) fn const_parameter_selector_operand_opt(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<ReflectionParameterSelector>> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Ok(None);
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Ok(None);
    };
    match inst_ref.op {
        Op::ConstI64 => match inst_ref.immediate {
            Some(Immediate::I64(value)) => Ok(Some(ReflectionParameterSelector::Position(value))),
            _ => Err(CodegenIrError::invalid_module(
                "ReflectionParameter position selector missing i64 immediate",
            )),
        },
        Op::ConstStr => {
            let Some(Immediate::Data(data)) = inst_ref.immediate else {
                return Ok(None);
            };
            let Some(literal) = ctx.module.data.strings.get(data.as_raw() as usize) else {
                return Err(CodegenIrError::missing_entry("data string", data.as_raw()));
            };
            Ok(Some(ReflectionParameterSelector::Name(
                reflection_literal_operand_string(literal)?,
            )))
        }
        _ => Ok(None),
    }
}

/// Reads a `ConstStr` or optional `ConstClassName` value from the module data pool, rejecting
/// non-literal operands.
pub(super) fn const_data_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    owner: &str,
    allow_class_name: bool,
) -> Result<String> {
    const_data_operand_opt(ctx, value, allow_class_name)?.ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "{} constructor with non-literal reflection argument",
            owner
        ))
    })
}

/// `const_data_operand` core that yields `Ok(None)` for non-literal operands (runtime
/// values, spread arguments) instead of failing, so metadata lookups can fall back to
/// empty metadata — the same result the zero-operand case produces.
pub(super) fn const_data_operand_opt(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    allow_class_name: bool,
) -> Result<Option<String>> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Ok(None);
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Ok(None);
    };
    let Some(Immediate::Data(data)) = inst_ref.immediate else {
        return Ok(None);
    };
    match inst_ref.op {
        Op::ConstStr => {
            let Some(literal) = ctx.module.data.strings.get(data.as_raw() as usize) else {
                return Err(CodegenIrError::missing_entry("data string", data.as_raw()));
            };
            Ok(Some(reflection_literal_operand_string(literal)?))
        }
        Op::ConstClassName if allow_class_name => Ok(Some(
            ctx.module
                .data
                .class_names
                .get(data.as_raw() as usize)
                .cloned()
                .ok_or_else(|| CodegenIrError::missing_entry("class data", data.as_raw()))?,
        )),
        _ => Ok(None),
    }
}


/// Converts a PHP literal selector to the UTF-8 spelling used by symbol metadata.
fn reflection_literal_operand_string(value: &str) -> Result<String> {
    String::from_utf8(elephc_builtin_contract::string_literal::literal_bytes(value))
        .map_err(|_| CodegenIrError::unsupported("Reflection name argument is not valid UTF-8"))
}

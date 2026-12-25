//! Purpose:
//! Lowers `Op::ScalarParamBind`, the by-value binding of a boxed `mixed` argument to a
//! declared nullable scalar or scalar-union parameter (`?string`, `?int`, `int|string|null`).
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction`.
//!
//! Key details:
//! - PHP binds a parameter with the same weak-mode scalar rules it applies to a typed property,
//!   so this reuses the typed-property tag plan and its always-boxed candidate emission: an
//!   exact member is retained, a coerced member is a fresh box, a refusal throws `TypeError`.
//! - `strict_types=1` keeps exact members and PHP's single `int`-to-`float` widening.
//! - The refusal names the parameter (`f(): Argument #N ($p) must be of type T, U given, called
//!   in F on line L`) through the slot's argument diagnostic, never a property name.
//! - The operand is borrowed: EIR lowering never hands this instruction an adoptable owner.

use super::*;
use crate::codegen::lower_inst::{expect_operand, store_if_result};

/// Emits one boxed parameter binding whose plan and message the immediate encodes.
pub(in crate::codegen::lower_inst) fn lower(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    let Some(Immediate::Data(data_id)) = inst.immediate else {
        return Err(CodegenIrError::unsupported("scalar_param_bind without a data immediate"));
    };
    let encoded = ctx.module.data.strings.get(data_id.as_raw() as usize).cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?;
    let (strict, declared, prefix, suffix) = decode(&encoded)
        .ok_or_else(|| CodegenIrError::unsupported(format!("malformed scalar_param_bind {encoded:?}")))?;
    let value = expect_operand(inst, 0)?;
    if !matches!(ctx.value_php_type(value)?.codegen_repr(), PhpType::Mixed) {
        return Err(CodegenIrError::unsupported("scalar_param_bind over an unboxed operand"));
    }
    let mut slot = PropertySlot {
        class_name: String::new(), property: String::from("param"), php_type: declared.clone(),
        offset: 0, is_declared: true, is_packed: false, width: None, is_reference: false,
        argument_type_error: Some((prefix, suffix)), reference_declaration: None,
    };
    let weak = plan_tag_actions(ctx, &slot)?
        .ok_or_else(|| CodegenIrError::unsupported("unsupported scalar parameter declaration"))?;
    let actions = if strict { reference_coercion::strict_actions(&declared, &weak) } else { weak };
    // Every arm materializes a box: a coerced member is boxed fresh, an exact one retained.
    slot.php_type = PhpType::Mixed;
    reference_coercion::emit_candidate(ctx, value, &slot, &actions)?;
    store_if_result(ctx, inst)
}

/// Decodes `"<w|s>\u{1f}<members>\u{1f}<prefix>\u{1f}<suffix>"` into strictness, the declared
/// type, and the message parts.
fn decode(encoded: &str) -> Option<(bool, PhpType, String, String)> {
    let mut parts = encoded.splitn(4, '\u{1f}');
    let strict = match parts.next()? {
        "w" => false,
        "s" => true,
        _ => return None,
    };
    let members = parts.next()?.chars().map(|letter| Some(match letter {
        'i' => PhpType::Int,
        'f' => PhpType::Float,
        's' => PhpType::Str,
        'b' => PhpType::Bool,
        'F' => PhpType::False,
        'n' => PhpType::Void,
        _ => return None,
    })).collect::<Option<Vec<_>>>()?;
    if members.is_empty() {
        return None;
    }
    Some((strict, PhpType::Union(members), parts.next()?.to_string(), parts.next()?.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The immediate round-trips strictness, every member letter, and both message parts.
    #[test]
    fn decodes_mode_members_and_message() {
        let (strict, declared, prefix, suffix) =
            decode("s\u{1f}ifsbFn\u{1f}f(): Argument #1 ($a) must be of type ?int, \u{1f} given").unwrap();
        assert!(strict);
        assert_eq!(declared, PhpType::Union(vec![
            PhpType::Int, PhpType::Float, PhpType::Str, PhpType::Bool, PhpType::False, PhpType::Void,
        ]));
        assert_eq!(prefix, "f(): Argument #1 ($a) must be of type ?int, ");
        assert_eq!(suffix, " given");
        assert!(decode("x\u{1f}i\u{1f}p\u{1f}s").is_none());
        assert!(decode("w\u{1f}q\u{1f}p\u{1f}s").is_none());
        assert!(decode("w\u{1f}\u{1f}p\u{1f}s").is_none());
    }
}

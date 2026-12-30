//! Purpose:
//! Checks which operands of a Mixed `+`, `-` or `*` are lent to the operator entry on the stack.
//!
//! Called from:
//! - Focused arithmetic lowering unit tests.
//!
//! Key details:
//! - Ints, bools and null share I64 storage but must keep their own runtime tags, since the
//!   operator entry names an operand by its tag in a `TypeError`.
//! - A pointer-like word has no operand tag and keeps the boxed path.

use super::{operand_cell, OperandCell};
use crate::types::PhpType;
use elephc_memoir::ValueTag;

/// Each raw payload is lent under the tag its heap box would carry; a Mixed value is passed on.
#[test]
fn lent_operands_keep_their_runtime_tags() {
    for (ty, tag) in [
        (PhpType::Int, ValueTag::INT),
        (PhpType::Bool, ValueTag::BOOL),
        (PhpType::False, ValueTag::BOOL),
        (PhpType::Array(Box::new(PhpType::Int)), ValueTag::INDEXED_ARRAY),
        (PhpType::Object("Point".to_string()), ValueTag::OBJECT),
        (PhpType::Callable, ValueTag::CALLABLE),
    ] {
        assert!(
            matches!(operand_cell(&ty), Some(OperandCell::Word(found)) if found == tag),
            "{ty:?} is lent under tag {tag}"
        );
    }
    assert!(matches!(operand_cell(&PhpType::Float), Some(OperandCell::Float)));
    assert!(matches!(operand_cell(&PhpType::Str), Some(OperandCell::Str)));
    assert!(matches!(operand_cell(&PhpType::TaggedScalar), Some(OperandCell::Tagged)));
    assert!(matches!(operand_cell(&PhpType::Void), Some(OperandCell::Null)));
    assert!(matches!(operand_cell(&PhpType::Mixed), Some(OperandCell::Boxed)));
    assert!(operand_cell(&PhpType::Pointer(None)).is_none());
}

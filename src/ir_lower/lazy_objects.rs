//! Purpose:
//! Puts the initialization of a lazy object in front of every property access that can reach one,
//! and in front of the operations that walk a whole object.
//!
//! Called from:
//! - `LoweringContext::emit_value()`, `emit_void()` and `emit_owned_value()`, for every operation.
//! - Lowerings that read all the properties of an object through a runtime walker.
//!
//! Key details:
//! - Only the receiver an operation reads is replaced, by a value borrowed from the original one,
//!   which its producer keeps releasing.
//! - Nothing is added unless the program can make an object lazy
//!   (`crate::reflection_prelude::lazy_objects()`).
//! - Accesses a compiler-generated accessor makes to a physical slot name the declaring class as
//!   their scope and pass over the property's hooks, like the reflection methods they serve.

use crate::ir::{CoreBuiltinOp, Immediate, IrType, Op, Ownership, ValueId};
use crate::ir_lower::context::{value_ir_type, LoweringContext};
use crate::names::php_symbol_key;
use crate::span::Span;
use crate::types::PhpType;

/// Returns the letter `__elephc_lazy_touch` knows a property operation by.
fn access_letter(op: Op, immediate: Option<&Immediate>) -> Option<char> {
    use crate::ir::PropertyFetchMode;
    Some(match op {
        Op::PropGet | Op::NullsafePropGet => 'r',
        Op::DynamicPropGet => match immediate {
            Some(Immediate::PropertyFetchMode(PropertyFetchMode::Probe)) => 'p',
            Some(Immediate::PropertyFetchMode(PropertyFetchMode::Isset | PropertyFetchMode::Empty)) => 'i',
            _ => 'r',
        },
        Op::PropGetForWrite | Op::LoadPropRefCell | Op::LoadPropRefCellChecked | Op::BindPropertyRefCell => 'w',
        Op::PropInitialized => 'i',
        Op::PropSet | Op::DynamicPropSet => 's',
        Op::PropUnset | Op::DynamicPropUnset => 'u',
        _ => return None,
    })
}

impl LoweringContext<'_, '_> {
    /// Returns the operands of `op` with a possibly lazy receiver replaced by the object that
    /// holds its properties.
    pub(crate) fn initialize_lazy_receiver(
        &mut self,
        op: Op,
        mut operands: Vec<ValueId>,
        immediate: Option<&Immediate>,
        span: Option<Span>,
    ) -> Vec<ValueId> {
        if !crate::reflection_prelude::lazy_objects() {
            return operands;
        }
        let Some(letter) = access_letter(op, immediate) else {
            return operands;
        };
        let Some(&receiver) = operands.first() else {
            return operands;
        };
        if !self.may_be_lazy(receiver) {
            return operands;
        }
        let mut scope = self.current_class.clone().unwrap_or_default();
        let (name, hooked) = match immediate {
            Some(Immediate::Data(data)) => {
                let Some(name) = self.data.strings.get(data.as_raw() as usize).cloned() else {
                    return operands;
                };
                let inside = self.in_own_property_accessor(&name);
                (self.lazy_text(&name, span), inside)
            }
            Some(Immediate::ReflectionPropertyRef { class, property }) => {
                let Some((owner, name)) = self.physical_property(*class, *property) else {
                    return operands;
                };
                scope = owner;
                (self.lazy_text(&name, span), true)
            }
            Some(Immediate::PropertyRef { .. }) => return operands,
            _ => {
                let Some(&name) = operands.get(1) else {
                    return operands;
                };
                if self.builder.value_php_type(name).codegen_repr() != PhpType::Str {
                    return operands;
                }
                (name, false)
            }
        };
        let place = if hooked { 'h' } else { '-' };
        let scope = scope.trim_start_matches('\\').to_string();
        let tag = self.lazy_text(&format!("{letter}{place}{scope}"), span);
        operands[0] = self.emit_borrowed_receiver(CoreBuiltinOp::LazyResolve, vec![receiver, name, tag], span);
        operands
    }

    /// Returns whether a clone of `object` must go through the lazy-object lowering.
    pub(crate) fn clones_lazily(&self, object: ValueId) -> bool {
        crate::reflection_prelude::lazy_objects() && !self.cloning_initialized && self.may_be_lazy(object)
    }

    /// Emits an operation that answers a receiver borrowed from its first operand.
    fn emit_borrowed_receiver(&mut self, operation: CoreBuiltinOp, operands: Vec<ValueId>, span: Option<Span>) -> ValueId {
        let php_type = self.builder.value_php_type(operands[0]);
        self.invalidate_callable_facts_after_user_code(
            Op::CoreBuiltin,
            &operands,
            Some(&Immediate::I64(operation.as_i64())),
            operation.effects(),
        );
        self.builder
            .emit_with_effects(
                Op::CoreBuiltin,
                operands,
                Some(Immediate::I64(operation.as_i64())),
                value_ir_type(&php_type),
                php_type,
                Ownership::Borrowed,
                operation.effects(),
                span,
            )
            .expect("a receiver is a value")
    }

    /// Emits a string constant.
    fn lazy_text(&mut self, text: &str, span: Option<Span>) -> ValueId {
        let data = self.intern_string(text);
        self.builder
            .emit_with_effects(
                Op::ConstStr,
                Vec::new(),
                Some(Immediate::Data(data)),
                IrType::Str,
                PhpType::Str,
                Ownership::for_php_type(&PhpType::Str),
                Op::ConstStr.default_effects(),
                span,
            )
            .expect("a constant is a value")
    }

    /// Returns whether a value can hold an object a program is able to make lazy.
    fn may_be_lazy(&self, value: ValueId) -> bool {
        match self.builder.value_php_type(value).codegen_repr() {
            PhpType::Mixed | PhpType::Union(_) => true,
            PhpType::Object(class) => {
                let class = class.trim_start_matches('\\');
                class.is_empty()
                    || php_symbol_key(class) == "stdclass"
                    || self.interfaces.contains_key(class)
                    || self.classes.get(class).is_some_and(|info| !info.is_internal)
                        && !class.starts_with("__Elephc")
                        && !class.starts_with("Reflection")
            }
            _ => false,
        }
    }

    /// Returns the declaring class and name of a property addressed by its position.
    fn physical_property(&self, class: u32, property: u32) -> Option<(String, String)> {
        let (owner, info) = self.classes.iter().find(|(_, info)| info.class_id == u64::from(class))?;
        let name = info.properties.get(property as usize)?.0.clone();
        let owner = info.property_declaring_classes.get(&name).unwrap_or(owner);
        Some((owner.clone(), name))
    }
}

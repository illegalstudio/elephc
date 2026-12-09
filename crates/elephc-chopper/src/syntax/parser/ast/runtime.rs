//! Purpose:
//! Retains source-level runtime expressions before native desugaring.
//!
//! Called from:
//! - The shared parser in runtime fragment mode and the Magician AST lowering.
//!
//! Key details:
//! - Computed members keep receiver and member evaluation separate.

use crate::syntax::names::Name;

use super::{BinOp, Expr, StaticReceiver, TypeExpr};

/// Runtime syntax that requires evaluation rules distinct from compiler desugaring.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeExpr {
    UnaryPlus(Expr),
    ObjectMemberCall {
        object: Expr,
        member: Expr,
        arguments: MemberArguments,
        nullsafe: bool,
    },
    StaticMember {
        class: RuntimeClassReceiver,
        member: RuntimeClassMember,
    },
    /// `$$name` / `${expr}`: the local whose name the operand evaluates to.
    VariableVariable(Expr),
    /// `base[]`: the element an append would create, valid only as a write target or as the
    /// source of a reference bind (`$x = &$base[];`).
    AppendSlot(Expr),
    GenericFunction {
        name: Name,
        type_args: Vec<TypeExpr>,
        arguments: MemberArguments,
    },
    GenericObjectMethod {
        object: Expr,
        method: String,
        type_args: Vec<TypeExpr>,
        arguments: MemberArguments,
        nullsafe: bool,
    },
    Write {
        target: Expr,
        operation: RuntimeWrite,
    },
    /// `[$a, "k" => $b, [$c]] = value` / `list(...) = value`: the pattern as written. As an
    /// expression it yields the right-hand side.
    Destructure {
        pattern: Vec<Option<RuntimeDestructureSlot>>,
        value: Expr,
    },
}

/// One slot of a destructuring pattern; a hole is `None` in the enclosing vector.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeDestructureSlot {
    /// The key to read for `"k" => $x`; positional slots read their index.
    pub key: Option<Expr>,
    pub target: RuntimeDestructureTarget,
}

/// Where a destructuring slot stores its element.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeDestructureTarget {
    /// A writable lvalue: a variable, property, element, static property or `base[]`.
    Lvalue(Expr),
    Nested(Vec<Option<RuntimeDestructureSlot>>),
}

/// Collects a pattern's operand expressions in source order.
fn pattern_exprs<'a>(pattern: &'a [Option<RuntimeDestructureSlot>], out: &mut Vec<&'a Expr>) {
    for slot in pattern.iter().flatten() {
        out.extend(slot.key.iter());
        match &slot.target {
            RuntimeDestructureTarget::Lvalue(target) => out.push(target),
            RuntimeDestructureTarget::Nested(nested) => pattern_exprs(nested, out),
        }
    }
}

/// Collects a pattern's mutable operand expressions in source order.
fn pattern_exprs_mut<'a>(pattern: &'a mut [Option<RuntimeDestructureSlot>], out: &mut Vec<&'a mut Expr>) {
    for slot in pattern.iter_mut().flatten() {
        out.extend(slot.key.iter_mut());
        match &mut slot.target {
            RuntimeDestructureTarget::Lvalue(target) => out.push(target),
            RuntimeDestructureTarget::Nested(nested) => pattern_exprs_mut(nested, out),
        }
    }
}

/// A statement-position write before target capture or update desugaring.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeWrite {
    Assign { op: Option<BinOp>, value: Expr },
    Append(Expr),
    /// `target = &source`: the source is any storage PHP can alias, including a by-reference
    /// call and an `AppendSlot`.
    BindReference(Expr),
    /// `target ??= value`: assigns only when the target is unset or null.
    NullCoalesce(Expr),
    IncDec { increment: bool, prefix: bool },
}

/// An invocation or first-class callable formed from a member access.
#[derive(Debug, Clone, PartialEq)]
pub enum MemberArguments {
    Call(Vec<Expr>),
    Callable,
}

/// Class selection for static runtime syntax.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeClassReceiver {
    Named(StaticReceiver),
    Computed(Expr),
}

/// A member selected by the static access operator.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeClassMember {
    ClassName,
    Property(String),
    ComputedProperty(Expr),
    Constant(String),
    ComputedConstant(Expr),
    Method { name: Expr, arguments: MemberArguments },
    GenericMethod { method: String, type_args: Vec<TypeExpr>, arguments: MemberArguments },
}

impl RuntimeExpr {
    /// Returns operand expressions in source evaluation order.
    pub fn exprs(&self) -> std::vec::IntoIter<&Expr> {
        let mut operands = Vec::new();
        let arguments = match self {
            Self::GenericFunction { arguments, .. } => Some(arguments),
            Self::GenericObjectMethod { object, arguments, .. } => {
                operands.push(object);
                Some(arguments)
            }
            Self::UnaryPlus(value) | Self::VariableVariable(value) | Self::AppendSlot(value) => {
                operands.push(value);
                None
            }
            Self::ObjectMemberCall { object, member, arguments, .. } => {
                operands.extend([object, member]);
                Some(arguments)
            }
            Self::StaticMember { class, member } => {
                if let RuntimeClassReceiver::Computed(value) = class {
                    operands.push(value);
                }
                match member {
                    RuntimeClassMember::ComputedProperty(value) | RuntimeClassMember::ComputedConstant(value) => {
                        operands.push(value);
                        None
                    }
                    RuntimeClassMember::Method { name, arguments } => {
                        operands.push(name);
                        Some(arguments)
                    }
                    RuntimeClassMember::GenericMethod { arguments, .. } => Some(arguments),
                    _ => None,
                }
            }
            Self::Write { target, operation } => {
                operands.push(target);
                if let RuntimeWrite::Assign { value, .. } | RuntimeWrite::Append(value) | RuntimeWrite::NullCoalesce(value) | RuntimeWrite::BindReference(value) = operation {
                    operands.push(value);
                }
                None
            }
            Self::Destructure { pattern, value } => {
                pattern_exprs(pattern, &mut operands);
                operands.push(value);
                None
            }
        };
        if let Some(MemberArguments::Call(args)) = arguments {
            operands.extend(args);
        }
        operands.into_iter()
    }

    /// Returns mutable operand expressions in source evaluation order.
    pub fn exprs_mut(&mut self) -> std::vec::IntoIter<&mut Expr> {
        let mut operands = Vec::new();
        let arguments = match self {
            Self::GenericFunction { arguments, .. } => Some(arguments),
            Self::GenericObjectMethod { object, arguments, .. } => {
                operands.push(object);
                Some(arguments)
            }
            Self::UnaryPlus(value) | Self::VariableVariable(value) | Self::AppendSlot(value) => {
                operands.push(value);
                None
            }
            Self::ObjectMemberCall { object, member, arguments, .. } => {
                operands.extend([object, member]);
                Some(arguments)
            }
            Self::StaticMember { class, member } => {
                if let RuntimeClassReceiver::Computed(value) = class {
                    operands.push(value);
                }
                match member {
                    RuntimeClassMember::ComputedProperty(value) | RuntimeClassMember::ComputedConstant(value) => {
                        operands.push(value);
                        None
                    }
                    RuntimeClassMember::Method { name, arguments } => {
                        operands.push(name);
                        Some(arguments)
                    }
                    RuntimeClassMember::GenericMethod { arguments, .. } => Some(arguments),
                    _ => None,
                }
            }
            Self::Write { target, operation } => {
                operands.push(target);
                if let RuntimeWrite::Assign { value, .. } | RuntimeWrite::Append(value) | RuntimeWrite::NullCoalesce(value) | RuntimeWrite::BindReference(value) = operation {
                    operands.push(value);
                }
                None
            }
            Self::Destructure { pattern, value } => {
                pattern_exprs_mut(pattern, &mut operands);
                operands.push(value);
                None
            }
        };
        if let Some(MemberArguments::Call(args)) = arguments {
            operands.extend(args);
        }
        operands.into_iter()
    }
}

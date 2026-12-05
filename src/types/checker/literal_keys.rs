//! Purpose:
//! Types the keys of an associative array literal and publishes the literal's key type for EIR.
//!
//! Called from:
//! - `crate::types::checker::inference::expr::basic` (the `ArrayLiteralAssoc` arm).
//!
//! Key details:
//! - A non-literal key is `Int` only when its inferred type is int-like AND the inference is
//!   trusted at that site; every other non-literal key is `Mixed`. An `Int` key slot whose keys
//!   are really strings makes `array_keys()` read each string key's pointer as an integer.
//! - EIR stamps the recorded key type on the literal's hash, so builtins checked against this
//!   type (`array_intersect_key`, `uksort`, ...) agree with the storage they receive.

use super::Checker;
use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, Visibility};
use crate::span::Span;
use crate::types::{normalized_array_key_type, PhpType, TypeEnv};

impl Checker {
    /// Infers one associative-literal key and returns the key type it contributes.
    ///
    /// Literal keys keep PHP's static normalization (`"5"` is int, `"k"` and `null` are
    /// strings). Any other key is `Int` when its type is int-like and trusted, else `Mixed`.
    pub(crate) fn assoc_literal_key_type(
        &mut self,
        key: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let inferred = self.infer_type(key, env)?;
        if matches!(
            key.kind,
            ExprKind::IntLiteral(_)
                | ExprKind::BoolLiteral(_)
                | ExprKind::FloatLiteral(_)
                | ExprKind::StringLiteral(_)
                | ExprKind::Null
        ) {
            return Ok(normalized_array_key_type(key, inferred));
        }
        let int_like = inferred.is_int_float_union()
            || matches!(inferred, PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Float);
        Ok(if int_like && self.literal_key_inference_is_trusted(key, env) {
            PhpType::Int
        } else {
            PhpType::Mixed
        })
    }

    /// Publishes an associative literal's key type for the current body scope.
    ///
    /// The key carries the scope because a trait method body is checked once per using class:
    /// one span can be `int`-keyed for class A and `mixed`-keyed for class B, and each class's
    /// lowered copy must read its own answer. Visits of one scope that disagree join to `Mixed`.
    ///
    /// Storage-discovery probes (member-receiver analysis) do not publish, like local reads.
    pub(crate) fn record_assoc_literal_key_type(&mut self, span: Span, key_ty: &PhpType) {
        if !span.identifies_a_node() {
            return;
        }
        if self.member_receiver_analysis_scopes.iter().any(|(function, scope)| {
            function == &self.current_function
                && crate::types::loop_storage_scope_is_within(&self.current_loop_storage_scope, scope)
        }) {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), span);
        let joined = match self.assoc_literal_key_types.get(&key) {
            Some(previous) if previous != key_ty => PhpType::Mixed,
            _ => key_ty.clone(),
        };
        self.assoc_literal_key_types.insert(key, joined);
    }

    /// Reports whether the checker's int-like answer for a key expression holds at run time.
    ///
    /// Not trusted: a local in a body that calls `eval()` anywhere (eval can rebind it, and a
    /// loop reaches the key again after an eval below it); a local that a reference can rewrite
    /// (`$arr = [&$j]; $arr[0] = "s";`); one not bound on every path (an unbound read is
    /// `null`, the key `""`); a suppressed variable or element read (`@$k`, `@$a[9]`: the `@`
    /// exists because the read can miss and yield `null`); and a method whose return is only
    /// inferred from a body that a subclass can override with a different type. Branching
    /// forms are trusted when every branch is.
    fn literal_key_inference_is_trusted(&self, key: &Expr, env: &TypeEnv) -> bool {
        match &key.kind {
            ExprKind::Variable(name)
            | ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => {
                !self.body_contains_eval
                    && self.local_binding_is_unaliased(name)
                    && !self.reference_taken_locals.contains(name)
                    && self.definitely_bound_locals.contains(name)
            }
            ExprKind::ErrorSuppress(inner) => {
                !matches!(inner.kind, ExprKind::Variable(_) | ExprKind::ArrayAccess { .. })
                    && self.literal_key_inference_is_trusted(inner, env)
            }
            ExprKind::Assignment { value, .. } => self.literal_key_inference_is_trusted(value, env),
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                self.literal_key_inference_is_trusted(then_expr, env)
                    && self.literal_key_inference_is_trusted(else_expr, env)
            }
            ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
                self.literal_key_inference_is_trusted(value, env)
                    && self.literal_key_inference_is_trusted(default, env)
            }
            ExprKind::Match { arms, default, .. } => {
                arms.iter().all(|(_, result)| self.literal_key_inference_is_trusted(result, env))
                    && default
                        .as_deref()
                        .is_none_or(|result| self.literal_key_inference_is_trusted(result, env))
            }
            ExprKind::MethodCall { object, method, .. } => {
                self.method_return_is_closed(object, method, env)
            }
            ExprKind::StaticMethodCall { receiver: StaticReceiver::Static, .. }
            | ExprKind::NullsafeMethodCall { .. }
            | ExprKind::NullsafeDynamicMethodCall { .. } => false,
            _ => true,
        }
    }

    /// Reports whether a method's return type cannot change under a subclass override.
    ///
    /// True for a declared return (an override must stay covariant), a final or private
    /// method, or a final class. Unknown receivers are not trusted.
    fn method_return_is_closed(&self, object: &Expr, method: &str, env: &TypeEnv) -> bool {
        let class_name = match &object.kind {
            ExprKind::Variable(name) => match env.get(name) {
                Some(PhpType::Object(class_name)) => class_name.clone(),
                _ => return false,
            },
            ExprKind::This => match &self.current_class {
                Some(class_name) => class_name.clone(),
                None => return false,
            },
            _ => return false,
        };
        let Some(info) = self.classes.get(class_name.trim_start_matches('\\')) else {
            return false;
        };
        let method_key = crate::names::php_symbol_key(method);
        let Some(sig) = info.methods.get(&method_key) else {
            return false;
        };
        sig.declared_return
            || info.is_final
            || info.final_methods.contains(&method_key)
            || info.method_visibilities.get(&method_key) == Some(&Visibility::Private)
    }
}

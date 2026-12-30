//! Purpose:
//! Boxes the scalar result of un-hinted functions and methods that can return the `null` of an
//! empty `array_pop()` / `array_shift()`, which the inferred type leaves out.
//!
//! Called from:
//! - `crate::types::checker::check_types_on_compiler_stack()`, once every body is checked.
//!
//! Key details:
//! - The checker types both builtins as the bare element, and lowering boxes their result as
//!   `mixed`. A function returned it through its inferred raw type, so the `null` of an empty
//!   stack became `0`, `""` or `false`. An `int`, `float`, `bool` or `string` has no spare value
//!   for `null`; the heap word of an array, an object or a closure has one and stays raw.
//! - It runs after checking on purpose. Only lowering sees the `mixed` type, so callers that use
//!   the result as an `int` still compile.
//! - The analysis ignores guards and statement order. It can box a result that is never `null`,
//!   which costs an allocation but does not change the value.

use std::collections::HashSet;

use crate::codegen_support::runtime::{
    is_user_filter_contract_method, is_user_wrapper_contract_method,
};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, Stmt};
use crate::types::dynamic_params::body_returns_matching;
use crate::types::{FunctionSig, PhpType};

use super::loop_storage::{collect_value_assignment_stmt, AssignedValue, LoopWrites};
use super::Checker;

/// The functions and methods found so far to return a hidden `null`.
#[derive(Default)]
struct HiddenNullReturns {
    /// Canonical function names, folded with `php_symbol_key`.
    functions: HashSet<String>,
    /// `(implementing class, method key)`.
    methods: HashSet<(String, String)>,
    /// The method keys of `methods`. A call matches by name, because its receiver class is not
    /// known here.
    method_names: HashSet<String>,
}

/// Returns whether lowering has to box the result of `signature` to keep a hidden `null`.
///
/// A declared type is a contract, and a generator or a by-reference function does not return the
/// value of its `return` statement directly.
fn boxes_hidden_null(signature: &FunctionSig) -> bool {
    !signature.declared_return
        && !signature.is_generator
        && !signature.by_ref_return
        && matches!(
            signature.return_type,
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
        )
}

/// Returns whether `body` can return the `null` of an empty array.
fn body_hides_null(body: &[Stmt], known: &HiddenNullReturns) -> bool {
    let mut writes = LoopWrites::default();
    for stmt in body {
        collect_value_assignment_stmt(stmt, &mut writes);
    }
    let mut locals: HashSet<&str> = HashSet::new();
    loop {
        let before = locals.len();
        for (name, value) in &writes.values {
            if let AssignedValue::Expr(value) = value {
                if value_hides_null(value, &locals, known) {
                    locals.insert(name);
                }
            }
        }
        if locals.len() == before {
            break;
        }
    }
    body_returns_matching(body, &|value| value_hides_null(value, &locals, known))
}

/// Returns whether `value` can be the `null` of an empty array, which its checker type leaves out.
fn value_hides_null(value: &Expr, locals: &HashSet<&str>, known: &HiddenNullReturns) -> bool {
    let hides = |inner: &Expr| value_hides_null(inner, locals, known);
    match &value.kind {
        ExprKind::Variable(name) => locals.contains(name.as_str()),
        ExprKind::ErrorSuppress(inner) => hides(inner),
        ExprKind::Assignment { value, result_target: None, .. } => hides(value),
        ExprKind::Ternary { then_expr, else_expr, .. } => hides(then_expr) || hides(else_expr),
        // Both forms yield their left side only when it is not null.
        ExprKind::NullCoalesce { default, .. } | ExprKind::ShortTernary { default, .. } => {
            hides(default)
        }
        ExprKind::Match { arms, default, .. } => {
            arms.iter().any(|(_, arm)| hides(arm)) || default.as_deref().is_some_and(hides)
        }
        ExprKind::FunctionCall { name, .. } => {
            let key = php_symbol_key(name.as_str().trim_start_matches('\\'));
            matches!(key.as_str(), "array_pop" | "array_shift") || known.functions.contains(&key)
        }
        ExprKind::MethodCall { method, .. }
        | ExprKind::NullsafeMethodCall { method, .. }
        | ExprKind::StaticMethodCall { method, .. } => {
            known.method_names.contains(&php_symbol_key(method))
        }
        _ => false,
    }
}

impl Checker {
    /// Finds every un-hinted function and method that can return a hidden `null`.
    ///
    /// Repeats until nothing new is found, because a function can return another one's result.
    fn hidden_null_returns(&self) -> HiddenNullReturns {
        let mut known = HiddenNullReturns::default();
        loop {
            let before = known.functions.len() + known.methods.len();
            for (name, decl) in &self.fn_decls {
                let Some(signature) = self.functions.get(name) else { continue };
                let key = php_symbol_key(name);
                if !decl.internal_prelude
                    && !known.functions.contains(&key)
                    && boxes_hidden_null(signature)
                    && body_hides_null(&decl.body, &known)
                {
                    known.functions.insert(key);
                }
            }
            // The variants of one function share their signature with the group.
            for (group, variants) in &self.function_variant_groups {
                let keys = || std::iter::once(group).chain(variants).map(|name| php_symbol_key(name));
                if keys().any(|key| known.functions.contains(&key)) {
                    known.functions.extend(keys());
                }
            }
            for (class_name, info) in &self.classes {
                if info.is_internal {
                    continue;
                }
                for method in &info.method_decls {
                    let key = php_symbol_key(&method.name);
                    let signatures =
                        if method.is_static { &info.static_methods } else { &info.methods };
                    // The runtime calls these through a fixed ABI that follows the return type.
                    let fixed_abi = is_user_wrapper_contract_method(&key)
                        || is_user_filter_contract_method(&key);
                    let id = (class_name.clone(), key);
                    if !fixed_abi
                        && !known.methods.contains(&id)
                        && signatures.get(&id.1).is_some_and(boxes_hidden_null)
                        && body_hides_null(&method.body, &known)
                    {
                        known.method_names.insert(id.1.clone());
                        known.methods.insert(id);
                    }
                }
            }
            if known.functions.len() + known.methods.len() == before {
                return known;
            }
        }
    }

    /// Gives every function and method with a hidden scalar `null` result a `mixed` return type.
    ///
    /// An inherited method takes the type of the class that implements it, and a signature
    /// recorded for a callable parameter or return follows the function it was copied from.
    pub(super) fn box_hidden_null_returns(&mut self) {
        let known = self.hidden_null_returns();
        let mut boxed: Vec<FunctionSig> = Vec::new();
        let mut widen = |signature: &mut FunctionSig| {
            if boxes_hidden_null(signature) {
                boxed.push(signature.clone());
                signature.return_type = PhpType::Mixed;
            }
        };
        for (name, signature) in &mut self.functions {
            if known.functions.contains(&php_symbol_key(name)) {
                widen(signature);
            }
        }
        for info in self.classes.values_mut() {
            for (signatures, owners) in [
                (&mut info.methods, &info.method_impl_classes),
                (&mut info.static_methods, &info.static_method_impl_classes),
            ] {
                for (key, signature) in signatures {
                    if owners.get(key).is_some_and(|owner| {
                        known.methods.contains(&(owner.clone(), key.clone()))
                    }) {
                        widen(signature);
                    }
                }
            }
        }
        for signature in self
            .callable_param_sigs
            .values_mut()
            .chain(self.callable_return_sigs.values_mut())
            .chain(self.callable_array_return_sigs.values_mut())
        {
            if boxes_hidden_null(signature)
                && boxed.iter().any(|origin| origin.same_callback_contract(signature))
            {
                signature.return_type = PhpType::Mixed;
            }
        }
    }
}

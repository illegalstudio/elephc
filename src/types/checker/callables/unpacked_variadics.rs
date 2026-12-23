//! Purpose:
//! Gives a variadic that a run-time unpack can fill the boxed container both sides of the call
//! agree on, before the callee's body is compiled for a narrower one.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::call`, for calls to declared functions.
//! - `crate::types::checker::inference`, for method, static and constructor calls, and for
//!   calls through a string or boxed callable.
//! - `crate::types::checker::driver`, for functions that were being resolved at the call.
//!
//! Key details:
//! - The unpacked values and names are only known at run time: `int ...$r` may receive the hash
//!   `["x" => 1]`, which `array<int>` storage cannot hold. EIR lowering
//!   (`ir_lower::expr::dynamic_spreads`) checks and converts each value to the declared type.
//! - Only the storage moves; the declared element type still checks direct calls.
//! - A list, or a hash with integer keys, whose values the checker knows to have one concrete
//!   type keeps the narrower container.

use super::super::Checker;
use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::signatures::{
    promote_variadic_to_descriptor_container, variadic_needs_descriptor_container,
};
use crate::types::{PhpType, TypeEnv};

impl Checker {
    /// Returns whether `args` unpacks an array whose keys or value types only run time knows.
    pub(crate) fn unpacks_runtime_shaped_array(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
        args.iter().any(|arg| {
            let ExprKind::Spread(source) = &arg.kind else {
                return false;
            };
            match &source.kind {
                ExprKind::ArrayLiteralMixed(_) => return true,
                ExprKind::ArrayLiteral(_) => return false,
                ExprKind::ArrayLiteralAssoc(entries) => {
                    // Literal keys are bound at compile time, like written named arguments.
                    return entries.iter().any(|(key, _)| {
                        !matches!(key.kind, ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_))
                    });
                }
                _ => {}
            }
            // An invalid source is reported by the call's own check.
            self.infer_type(source, env).is_ok_and(|ty| match ty.codegen_repr() {
                PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
                // Integer keys only give positions, so such a hash unpacks like a list.
                PhpType::AssocArray { key, value } => {
                    *key != PhpType::Int || value.codegen_repr() == PhpType::Mixed
                }
                _ => true,
            })
        })
    }

    /// Moves function `name`'s variadic to the boxed container when `args` can fill it at run
    /// time. A function whose body is being resolved is left to
    /// [`Checker::promote_pending_unpacked_variadics`].
    pub(crate) fn promote_unpacked_function_variadic(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if !self.functions.get(name).is_some_and(variadic_needs_descriptor_container)
            || !self.unpacks_runtime_shaped_array(args, env)
        {
            return Ok(());
        }
        self.promote_descriptor_variadic_container(name)?;
        if self.functions.get(name).is_some_and(variadic_needs_descriptor_container) {
            self.pending_unpacked_variadics.insert(name.to_string());
        }
        Ok(())
    }

    /// Notes a string literal that spells a user callable: `$name = "f"; $name(...$args)` calls
    /// `f` directly, but the checker only sees a string callee.
    pub(crate) fn record_callable_name_literal(&mut self, value: &str) {
        if value.contains("::") || self.canonical_function_name_folded(value).is_some() {
            self.callable_name_literals.insert(value.to_string());
        }
    }

    /// Notes a call that unpacks a run-time array into a callee held in a string or boxed value.
    /// [`Checker::promote_pending_unpacked_variadics`] promotes the callables it may name.
    pub(crate) fn record_unpack_into_unnamed_callee(&mut self, args: &[Expr], env: &TypeEnv) {
        if !self.unpacks_into_unnamed_callee && self.unpacks_runtime_shaped_array(args, env) {
            self.unpacks_into_unnamed_callee = true;
        }
    }

    /// Promotes the variadics that could not be while bodies were being resolved: those of
    /// functions that unpacked a run-time array into themselves, and those of the callables a
    /// string callee may name.
    pub(crate) fn promote_pending_unpacked_variadics(&mut self) -> Result<(), CompileError> {
        if self.unpacks_into_unnamed_callee {
            for name in self.callable_name_literals.clone() {
                if let Some((_, method)) = name.rsplit_once("::") {
                    self.promote_method_variadics(&crate::names::php_symbol_key(method));
                } else if let Some(function) = self.canonical_function_name_folded(&name) {
                    self.pending_unpacked_variadics.insert(function);
                }
            }
        }
        while let Some(name) = self.pending_unpacked_variadics.pop_first() {
            self.promote_descriptor_variadic_container(&name)?;
        }
        Ok(())
    }

    /// Moves the variadic of every user method named `method` to the boxed container when `args`
    /// can fill it at run time.
    pub(crate) fn promote_unpacked_method_variadics(
        &mut self,
        method: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
            && self.unpacks_runtime_shaped_array(args, env)
        {
            self.promote_method_variadics(&crate::names::php_symbol_key(method));
        }
    }

    /// Moves the variadic of every user method with symbol key `key` to the boxed container.
    ///
    /// The receiver's class may select an override or an interface's implementation, and all of
    /// them must read the one container the call builds, so they move together.
    fn promote_method_variadics(&mut self, key: &str) {
        for info in self.classes.values_mut().filter(|info| !info.is_internal) {
            for table in [&mut info.methods, &mut info.static_methods] {
                table.get_mut(key).map(promote_variadic_to_descriptor_container);
            }
        }
        for info in self.interfaces.values_mut() {
            for table in [&mut info.methods, &mut info.static_methods] {
                table.get_mut(key).map(promote_variadic_to_descriptor_container);
            }
        }
    }
}

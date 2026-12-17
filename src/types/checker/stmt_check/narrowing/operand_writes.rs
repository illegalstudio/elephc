//! Purpose:
//! Bounds which local bindings a boolean-chain operand can rebind while it is evaluated.
//!
//! Called from:
//! - `super::conditions`, when a later `&&` / `||` operand is not provably effect-free and the
//!   guards established by earlier operands must be kept or dropped one binding at a time.
//! - `crate::types::checker::integer_locals`, which needs the locals each call of a body may
//!   rebind before deciding which locals hold only integer arithmetic.
//!
//! Key details:
//! - The walk is syntactic and conservative: an expression shape it does not know ends the
//!   analysis, and the caller then drops every earlier guard, as it did before this module.
//! - Only DIRECT writes are collected: assignments, increments, `unset` operands, by-reference
//!   arguments and by-reference closure captures. Code that runs behind a call can reach a local solely
//!   through an alias, which the caller excludes with `Checker::local_binding_is_unaliased`.
//! - A call through a value (`$f(...)`, `(expr)(...)`, `call_user_func` with a callback that is
//!   not a literal name) is an unknown shape: a callable string the compiler resolves can name
//!   `eval`, which rebinds any local of the calling scope.
//! - A method call with a dynamic receiver is resolved by NAME across every known class and
//!   interface: an argument counts as written when any method of that name takes it by
//!   reference. A constructor or static call NAMES its class, so it resolves on that class and
//!   its parents instead of scanning the program.
//! - Guards on property places are never kept through this path: any user code may write them.

use std::collections::HashSet;

use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, Expr, ExprKind, InstanceOfTarget, StaticReceiver};
use crate::types::FunctionSig;

use super::Checker;

#[cfg(test)]
thread_local! {
    /// Classes and interfaces visited while resolving by-reference flags in this test thread.
    static CLASS_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Resets the by-ref resolution scan counter for one test.
#[cfg(test)]
pub(in crate::types::checker) fn reset_class_scans() {
    CLASS_SCANS.with(|scans| scans.set(0));
}

/// Returns the number of classes/interfaces the by-ref resolution visited since the reset.
#[cfg(test)]
pub(in crate::types::checker) fn class_scans() -> usize {
    CLASS_SCANS.with(|scans| scans.get())
}

/// Builtins that write the calling scope's locals without naming them as arguments.
const SCOPE_WRITING_BUILTINS: &[&str] = &["eval", "extract", "parse_str"];

/// Builtins that call the function their first argument names; `forward_static_call*()`
/// map to them through `call_user_func_equivalent()`.
const CALLBACK_FORWARDING_BUILTINS: &[&str] = &["call_user_func", "call_user_func_array"];

impl Checker {
    /// Returns the locals `expr` may rebind directly, or `None` when its effects are unknown.
    pub(in crate::types::checker) fn boolean_operand_local_writes(&self, expr: &Expr) -> Option<HashSet<String>> {
        let mut written = HashSet::new();
        self.collect_operand_local_writes(expr, &mut written).then_some(written)
    }

    /// Adds every local `expr` may rebind to `written`; `false` means the walk met an unknown shape.
    fn collect_operand_local_writes(&self, expr: &Expr, written: &mut HashSet<String>) -> bool {
        match &expr.kind {
            ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
            | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::Variable(_) | ExprKind::This
            | ExprKind::ConstRef(_) | ExprKind::ClassConstant { .. }
            | ExprKind::ScopedConstantAccess { .. } | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::MagicConstant(_) => true,
            ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::BitNot(inner)
            | ExprKind::ErrorSuppress(inner) | ExprKind::Print(inner) | ExprKind::Throw(inner)
            | ExprKind::Clone(inner) | ExprKind::Cast { expr: inner, .. }
            | ExprKind::ObjectClassName { object: inner }
            | ExprKind::PropertyAccess { object: inner, .. }
            | ExprKind::NullsafePropertyAccess { object: inner, .. } => {
                self.collect_operand_local_writes(inner, written)
            }
            ExprKind::BinaryOp { left, right, .. }
            | ExprKind::NullCoalesce { value: left, default: right }
            | ExprKind::ShortTernary { value: left, default: right }
            | ExprKind::ArrayAccess { array: left, index: right } => {
                self.collect_operand_local_writes(left, written)
                    && self.collect_operand_local_writes(right, written)
            }
            ExprKind::InstanceOf { value, target } => {
                matches!(target, InstanceOfTarget::Name(_))
                    && self.collect_operand_local_writes(value, written)
            }
            ExprKind::Ternary { condition, then_expr, else_expr } => {
                self.collect_operand_local_writes(condition, written)
                    && self.collect_operand_local_writes(then_expr, written)
                    && self.collect_operand_local_writes(else_expr, written)
            }
            ExprKind::ArrayLiteral(elements) => {
                elements.iter().all(|element| self.collect_operand_local_writes(element, written))
            }
            ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().all(|(key, value)| {
                self.collect_operand_local_writes(key, written)
                    && self.collect_operand_local_writes(value, written)
            }),
            ExprKind::ArrayLiteralMixed(entries) => entries.iter().all(|entry| {
                // A `&$place` entry aliases its place, which a later store can then reach.
                !matches!(entry, ArrayEntry::Reference(_) | ArrayEntry::KeyReference(..))
                    && entry.exprs().all(|inner| self.collect_operand_local_writes(inner, written))
            }),
            ExprKind::Assignment { target, value, result_target, prelude, .. } => {
                // A desugared assignment carries statements and a second target; neither is
                // described by the place walk below.
                result_target.is_none()
                    && prelude.is_empty()
                    && !matches!(value.kind, ExprKind::Reference(_))
                    && self.collect_written_place(target, written)
                    && self.collect_operand_local_writes(value, written)
            }
            ExprKind::PreIncrement(name) | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name) | ExprKind::PostDecrement(name) => {
                written.insert(name.clone());
                true
            }
            ExprKind::Closure { capture_refs, .. } => {
                // The body does not run here, but a by-reference capture is a new alias.
                written.extend(capture_refs.iter().cloned());
                true
            }
            ExprKind::FunctionCall { name, args } => {
                let canonical = php_symbol_key(name.as_str().trim_start_matches('\\'));
                if SCOPE_WRITING_BUILTINS.contains(&canonical.as_str()) {
                    return false;
                }
                if crate::types::checker::is_unset_call(&canonical) {
                    // A language construct: its signature has no by-reference flag, yet it
                    // ends the binding of every place it names.
                    return self.collect_call_argument_writes(args, None, written);
                }
                let forwarder = crate::builtins::call_user_func_equivalent(&canonical);
                if CALLBACK_FORWARDING_BUILTINS.contains(&forwarder) {
                    return self.collect_forwarded_call_writes(forwarder, args, written);
                }
                let ref_params = self.direct_call_ref_params(name.as_str(), &canonical, args);
                self.collect_call_argument_writes(args, ref_params.as_deref(), written)
            }
            ExprKind::MethodCall { object, method, args }
            | ExprKind::NullsafeMethodCall { object, method, args } => {
                let ref_params = self.method_call_ref_params(method, args);
                self.collect_operand_local_writes(object, written)
                    && self.collect_call_argument_writes(args, ref_params.as_deref(), written)
            }
            ExprKind::StaticMethodCall { receiver, method, args } => {
                let ref_params = self
                    .static_receiver_class(receiver)
                    .and_then(|class| self.named_class_ref_params(class, method, args.len()))
                    .or_else(|| self.method_call_ref_params(method, args));
                self.collect_call_argument_writes(args, ref_params.as_deref(), written)
            }
            ExprKind::NewObject { class_name, args } => {
                let ref_params = self
                    .named_class_ref_params(class_name.as_str(), "__construct", args.len())
                    .or_else(|| self.method_call_ref_params("__construct", args));
                self.collect_call_argument_writes(args, ref_params.as_deref(), written)
            }
            ExprKind::NewScopedObject { receiver, args } => {
                let ref_params = self
                    .static_receiver_class(receiver)
                    .and_then(|class| self.named_class_ref_params(class, "__construct", args.len()))
                    .or_else(|| self.method_call_ref_params("__construct", args));
                self.collect_call_argument_writes(args, ref_params.as_deref(), written)
            }
            // `$f(...)` and `(expr)(...)` fall through: the callee is named by a value, and a
            // callable string the compiler resolves can name `eval`.
            _ => false,
        }
    }

    /// Walks a `call_user_func` / `call_user_func_array` call. Only a literal callback name
    /// proves the callee is not a scope-writing builtin; any other callback is unknown.
    fn collect_forwarded_call_writes(
        &self, forwarder: &str, args: &[Expr], written: &mut HashSet<String>,
    ) -> bool {
        let Some((callback, forwarded)) = args.split_first() else {
            return false;
        };
        let ExprKind::StringLiteral(target) = &callback.kind else {
            return false;
        };
        let canonical = php_symbol_key(target.trim_start_matches('\\'));
        if SCOPE_WRITING_BUILTINS.contains(&canonical.as_str()) {
            return false;
        }
        // `call_user_func` hands its tail to the callee's parameters in order. The array form
        // packs them, so every place-shaped argument is treated as written.
        let ref_params = (forwarder == "call_user_func")
            .then(|| self.direct_call_ref_params(target, &canonical, forwarded))
            .flatten();
        self.collect_call_argument_writes(forwarded, ref_params.as_deref(), written)
    }

    /// Returns the by-reference flags of a direct call's parameters, when every argument maps to
    /// its parameter by position. `None` makes the caller treat each argument as by-reference.
    fn direct_call_ref_params(
        &self, name: &str, canonical: &str, args: &[Expr],
    ) -> Option<Vec<bool>> {
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))) {
            return None;
        }
        let sig = self.canonical_function_name_folded(name.trim_start_matches('\\'))
            .and_then(|canonical| self.functions.get(&canonical).cloned())
            .or_else(|| crate::types::signatures::builtin_call_sig(canonical))?;
        Some((0..args.len()).map(|index| argument_binds_by_reference(&sig, index)).collect())
    }

    /// Returns the by-reference flags a call to a method named `method` can apply, whatever
    /// class the receiver turns out to be: an argument position is by-reference when ANY known
    /// method of that name declares it so. `None` makes the caller treat each argument as
    /// by-reference.
    ///
    /// The receiver's class is not consulted, so a guard that narrowed the receiver earlier in
    /// the same chain cannot change the answer. A name no class or interface declares is left
    /// unknown, and so is `__invoke`, which forwards to a closure this lookup cannot see.
    /// Returns the by-ref flags of `method` on one KNOWN class, walking its parents.
    ///
    /// `None` keeps the caller on the conservative name-wide union when the class, or one of its
    /// parents, is outside the checked table (extern, builtin gap, dynamic receiver).
    fn named_class_ref_params(&self, class_name: &str, method: &str, args_len: usize) -> Option<Vec<bool>> {
        let key = php_symbol_key(method);
        if key == "__invoke" {
            return None;
        }
        let root = class_name.trim_start_matches('\\');
        if let Some(interface) = self.interfaces.get(root) {
            #[cfg(test)]
            CLASS_SCANS.with(|scans| scans.set(scans.get() + 1));
            if let Some(sig) = interface.methods.get(&key).or_else(|| interface.static_methods.get(&key)) {
                return Some(Self::by_ref_flags(sig, args_len));
            }
            return Some(vec![false; args_len]);
        }
        if !self.classes.contains_key(root) {
            return None;
        }
        let mut current = Some(root.to_string());
        while let Some(name) = current {
            let Some(class) = self.classes.get(&name) else {
                return None;
            };
            #[cfg(test)]
            CLASS_SCANS.with(|scans| scans.set(scans.get() + 1));
            if let Some(sig) = class.methods.get(&key).or_else(|| class.static_methods.get(&key)) {
                return Some(Self::by_ref_flags(sig, args_len));
            }
            current = class.parent.clone();
        }
        Some(vec![false; args_len])
    }

    /// Returns the class a static receiver names, when it is statically known here.
    fn static_receiver_class<'a>(&'a self, receiver: &'a StaticReceiver) -> Option<&'a str> {
        match receiver {
            StaticReceiver::Named(name) => Some(name.as_str()),
            StaticReceiver::Self_ | StaticReceiver::Static => self.current_class.as_deref(),
            StaticReceiver::Parent => {
                let current = self.current_class.as_deref()?;
                self.classes.get(current)?.parent.as_deref()
            }
            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
        }
    }

    /// Builds the per-argument by-ref flags a signature declares.
    fn by_ref_flags(sig: &FunctionSig, args_len: usize) -> Vec<bool> {
        (0..args_len).map(|index| argument_binds_by_reference(sig, index)).collect()
    }

    fn method_call_ref_params(&self, method: &str, args: &[Expr]) -> Option<Vec<bool>> {
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))) {
            return None;
        }
        let key = php_symbol_key(method);
        if key == "__invoke" {
            return None;
        }
        let cache_key = (key.clone(), args.len());
        if let Some(cached) = self
            .named_ref_params
            .borrow()
            .as_ref()
            .and_then(|cache| cache.get(&cache_key))
        {
            return cached.clone();
        }
        let class_sigs = self.classes.values()
            .flat_map(|class| [class.methods.get(&key), class.static_methods.get(&key)]);
        let interface_sigs = self.interfaces.values()
            .flat_map(|interface| [interface.methods.get(&key), interface.static_methods.get(&key)]);
        let mut flags: Option<Vec<bool>> = None;
        for sig in class_sigs.chain(interface_sigs).flatten() {
            #[cfg(test)]
            CLASS_SCANS.with(|scans| scans.set(scans.get() + 1));
            let flags = flags.get_or_insert_with(|| vec![false; args.len()]);
            for (index, flag) in flags.iter_mut().enumerate() {
                *flag |= argument_binds_by_reference(sig, index);
            }
        }
        self.named_ref_params
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .insert(cache_key, flags.clone());
        flags
    }

    /// Drops the dynamic-receiver by-ref cache after a schema patch changes a signature.
    pub(crate) fn invalidate_named_ref_params(&self) {
        *self.named_ref_params.borrow_mut() = None;
    }

    /// Walks call arguments, recording the places passed to by-reference parameters.
    fn collect_call_argument_writes(
        &self, args: &[Expr], ref_params: Option<&[bool]>, written: &mut HashSet<String>,
    ) -> bool {
        args.iter().enumerate().all(|(index, arg)| {
            let value = match &arg.kind {
                ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value.as_ref(),
                _ => arg,
            };
            let by_ref = ref_params.map_or(true, |flags| flags.get(index).copied().unwrap_or(true));
            if by_ref && is_place_shape(value) {
                return self.collect_written_place(value, written);
            }
            self.collect_operand_local_writes(value, written)
        })
    }

    /// Records the local a written place is rooted at, walking the place's own operands.
    ///
    /// A write through `$x[...]` can turn a null or scalar `$x` into an array, so the root local
    /// counts as rebound. A write through `$x->p` cannot rebind `$x` itself.
    fn collect_written_place(&self, place: &Expr, written: &mut HashSet<String>) -> bool {
        match &place.kind {
            ExprKind::Variable(name) => {
                written.insert(name.clone());
                true
            }
            ExprKind::ArrayAccess { array, index } => {
                self.collect_written_place(array, written)
                    && self.collect_operand_local_writes(index, written)
            }
            ExprKind::PropertyAccess { object, .. } => {
                self.collect_operand_local_writes(object, written)
            }
            ExprKind::StaticPropertyAccess { .. } => true,
            _ => false,
        }
    }
}

/// Returns whether positional argument `index` of a call to `sig` binds by reference.
///
/// The variadic collector is the last declared parameter, so a tail argument shares its flag.
/// Without a collector, surplus arguments are passed by value.
fn argument_binds_by_reference(sig: &FunctionSig, index: usize) -> bool {
    sig.ref_params.get(index).copied().unwrap_or_else(|| {
        sig.variadic.is_some() && sig.ref_params.last().copied().unwrap_or(false)
    })
}

/// Returns whether an argument is a writable place rather than a computed value.
fn is_place_shape(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Variable(_) | ExprKind::ArrayAccess { .. } | ExprKind::PropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    )
}

#[cfg(test)]
mod tests {
    /// Repeated dynamic-receiver calls of one method name reuse the name-wide by-ref union.
    ///
    /// Symfony's web build resolves thousands of `$object->method()` calls by name, and each
    /// resolution used to walk every class and interface. The cache is keyed by `(name, arity)`
    /// and dropped at every checking round, so growing the operand chain must not multiply the
    /// lookup walk.
    #[test]
    fn repeated_dynamic_method_calls_resolve_the_name_once() {
        fn scans_for(calls: usize) -> usize {
            let mut source = String::from("<?php\n");
            for index in 0..50 {
                source.push_str(&format!(
                    "class R{index} {{ public function touch(int &$x) {{ $x = {index}; }} }}\n"
                ));
            }
            source.push_str("function run($object) { $x = 0; $ok = true");
            for _ in 0..calls {
                source.push_str(" && $object->touch($x)");
            }
            source.push_str("; return $ok; }\n$o = new R0(); run($o);\n");
            let tokens = crate::lexer::tokenize(&source).expect("tokenize the fixture");
            let program = crate::parser::parse(&tokens).expect("parse the fixture");
            super::reset_class_scans();
            crate::types::check(&program).expect("check the fixture");
            super::class_scans()
        }
        let one = scans_for(1);
        let four = scans_for(4);
        assert!(
            four < one * 2,
            "four dynamic calls scanned {four} classes versus {one} for one call"
        );
    }

    /// A constructor call names its class: resolving its by-reference parameters must visit
    /// that class and its parents, not every class in the program.
    #[test]
    fn a_known_constructor_does_not_scan_every_class() {
        let mut source = String::from("<?php\n");
        for index in 0..50 {
            source.push_str(&format!(
                "class C{index} {{ public function __construct(int &$x) {{ $x = {index}; }} }}\n"
            ));
        }
        source.push_str(
            "class Target { public function __construct(int &$x) { $x = 7; } }\n\
             $x = 0; $object = new Target($x); echo $x;\n",
        );
        let tokens = crate::lexer::tokenize(&source).expect("tokenize the fixture");
        let program = crate::parser::parse(&tokens).expect("parse the fixture");
        super::reset_class_scans();
        crate::types::check(&program).expect("check the fixture");
        let scans = super::class_scans();
        assert!(scans <= 8, "a known constructor scanned {scans} classes");
    }
}

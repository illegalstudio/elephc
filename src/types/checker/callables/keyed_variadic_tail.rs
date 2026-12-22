//! Purpose:
//! Decides when a direct call can put string keys into a variadic collector, and moves the
//! collectors such a call can reach onto the hash-capable container.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution` for function calls.
//! - `crate::types::checker::inference::objects` for method, static, interface and `new` calls.
//!
//! Key details:
//! - A keyed tail is lowered as a hash, so the callee body must read its collector through
//!   `crate::types::signatures::descriptor_variadic_container`, not as typed indexed storage.
//! - A method call dispatches on the runtime class: every body the call can reach moves together.
//!   `new C` and `parent::__construct()` run one known constructor, so only that body moves.
//! - The parameter type stays `array<mixed>` for callers. A body that certainly receives names
//!   reads the collector as PHP's exact `array`, whose list-or-hash storage builtins check.
//! - Only storage moves. A declared element type stays in `param_type_exprs`, which is what the
//!   call's arguments are checked against.

use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;

/// What the checker knows about the string keys a call puts into a variadic tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum VariadicTailKeys {
    /// The tail is a list.
    Absent,
    /// The tail comes from storage that is a list or a hash at run time (`array $a`, `mixed`).
    Possible,
    /// The tail has a name, or comes from a value whose type says it has string keys.
    Present,
}

impl Checker {
    /// Classifies the string keys `args` can put into `sig`'s variadic collector.
    ///
    /// A by-reference collector, and the hidden one that backs `func_get_args()`, never collect
    /// names here and answer `Absent`.
    pub(crate) fn call_variadic_tail_keys(
        &mut self,
        sig: &FunctionSig,
        args: &[Expr],
        env: &TypeEnv,
    ) -> VariadicTailKeys {
        let Some(index) = crate::types::signatures::variadic_param_index(sig) else {
            return VariadicTailKeys::Absent;
        };
        if sig.ref_params.get(index).copied().unwrap_or(false)
            || sig.variadic.as_deref() == Some(crate::func_args::HIDDEN_ARGS_PARAM)
        {
            return VariadicTailKeys::Absent;
        }
        let regular = &sig.params[..crate::types::call_args::regular_param_count(sig)];
        args.iter()
            .map(|arg| match &arg.kind {
                ExprKind::NamedArg { name, .. }
                    if !regular.iter().any(|(param, _)| param == name) =>
                {
                    VariadicTailKeys::Present
                }
                ExprKind::Spread(inner) => self.spread_source_keys(inner, env),
                _ => VariadicTailKeys::Absent,
            })
            .max()
            .unwrap_or(VariadicTailKeys::Absent)
    }

    /// Classifies the string keys a spread source can carry into a variadic tail.
    ///
    /// A hash keyed only by integers unpacks positionally, like a list, when its values have one
    /// concrete type, so a sorted list still fills a typed variadic. It needs the boxed container
    /// when its values are `mixed` (lowering can only convert values the checker proved to be the
    /// variadic's scalar) or when an entry of it is bound by reference somewhere in the body
    /// (lowering then holds its values boxed, which the checked value type does not show), or when
    /// it is a by-reference parameter or capture of the body (code outside it can store other
    /// values, and a closure's capture keeps the type it had when the closure was checked).
    fn spread_source_keys(&mut self, source: &Expr, env: &TypeEnv) -> VariadicTailKeys {
        let source_ty = match &source.kind {
            ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_) => {
                return VariadicTailKeys::Present;
            }
            ExprKind::ArrayLiteral(items) => {
                return items
                    .iter()
                    .map(|item| match &item.kind {
                        ExprKind::Spread(nested) => self.spread_source_keys(nested, env),
                        _ => VariadicTailKeys::Absent,
                    })
                    .max()
                    .unwrap_or(VariadicTailKeys::Absent);
            }
            ExprKind::Variable(name) => {
                if self.keyed_variadic_locals.contains(name) {
                    return VariadicTailKeys::Present;
                }
                env.get(name).cloned()
            }
            // An error here is reported by the call check, which infers every argument.
            _ => self.infer_type(source, env).ok(),
        };
        match source_ty {
            Some(PhpType::AssocArray { key, value }) => {
                let boxed = *key != PhpType::Int
                    || matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                    || matches!(&source.kind, ExprKind::Variable(name)
                        if self.reference_entry_locals.contains(name)
                            || self.active_external_ref_bindings.contains(name));
                if boxed { VariadicTailKeys::Present } else { VariadicTailKeys::Absent }
            }
            Some(PhpType::Iterable) => VariadicTailKeys::Present,
            // `array<mixed>` storage can hold a hash at run time.
            Some(PhpType::Array(element)) if element.codegen_repr() == PhpType::Mixed => {
                VariadicTailKeys::Possible
            }
            Some(PhpType::Mixed | PhpType::Union(_)) => VariadicTailKeys::Possible,
            _ => VariadicTailKeys::Absent,
        }
    }

    /// Records what a call puts into the collector of the function named `name`, and returns
    /// whether its body must be checked again with other collector storage or another type.
    ///
    /// The body of a function whose tail certainly has names reads its collector as PHP's exact
    /// `array` (`keyed_variadic_body_type`). One that only may have them keeps `array<mixed>`,
    /// so builtins that need a list keep accepting it.
    pub(crate) fn note_function_variadic_tail(
        &mut self,
        name: &str,
        sig: &FunctionSig,
        args: &[Expr],
        env: &TypeEnv,
    ) -> bool {
        let keys = self.call_variadic_tail_keys(sig, args, env);
        if keys == VariadicTailKeys::Absent {
            return false;
        }
        let marked = keys == VariadicTailKeys::Present && self.mark_keyed_variadic_function(name);
        marked || crate::types::signatures::variadic_needs_descriptor_container(sig)
    }

    /// Marks a function, and every variant of a conditional one, as collecting string keys.
    /// Returns whether the mark is new.
    pub(crate) fn mark_keyed_variadic_function(&mut self, name: &str) -> bool {
        for variant in self.function_variant_groups.get(name).cloned().unwrap_or_default() {
            self.keyed_variadic_collectors.insert(variant);
        }
        self.keyed_variadic_collectors.insert(name.to_string())
    }

    /// Returns the type a body reads its by-value collector as: PHP's exact `array` when a call
    /// puts string keys into it, else the storage type `storage`.
    ///
    /// `array<mixed>` storage may hold a hash too, but builtins take that type for a list.
    pub(crate) fn keyed_variadic_body_type(&self, body: &str, storage: &PhpType) -> PhpType {
        let keyed = self.keyed_variadic_collectors.contains(body)
            && *storage == crate::types::signatures::descriptor_variadic_container();
        if keyed { PhpType::php_array() } else { storage.clone() }
    }

    /// Prepares a class method for a call that can fill its collector with string keys.
    ///
    /// Moves the collector of the called method, of every ancestor's version of it, and of every
    /// override below them, because the body that runs is chosen from the receiver at runtime.
    pub(crate) fn prepare_method_for_keyed_variadic_tail(
        &mut self,
        class_name: &str,
        method_key: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        let Some(sig) = self.class_method_sig(class_name, method_key).cloned() else {
            return;
        };
        let keys = self.call_variadic_tail_keys(&sig, args, env);
        if keys != VariadicTailKeys::Absent {
            self.promote_method_family_variadic_container(class_name, method_key, keys);
        }
    }

    /// Prepares the one constructor that `new class_name(...)`, or a scoped call such as
    /// `parent::__construct(...)`, runs with `args`.
    ///
    /// Neither form dispatches on a runtime class, so the constructors of ancestors and of
    /// descendants with their own body keep their collectors. Classes that inherit the body
    /// share its storage. `new static` prepares each class it can construct in turn.
    pub(crate) fn prepare_constructor_for_keyed_variadic_tail(
        &mut self,
        class_name: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        const CONSTRUCTOR: &str = "__construct";
        let Some((sig, body_class)) = crate::types::constructor_owner(&self.classes, class_name)
            .and_then(|(owner, info)| {
                let body_class = info
                    .method_impl_classes
                    .get(CONSTRUCTOR)
                    .cloned()
                    .unwrap_or_else(|| owner.to_string());
                Some((info.methods.get(CONSTRUCTOR)?.clone(), body_class))
            })
        else {
            return;
        };
        let keys = self.call_variadic_tail_keys(&sig, args, env);
        if keys == VariadicTailKeys::Absent {
            return;
        }
        if keys == VariadicTailKeys::Present {
            self.keyed_variadic_collectors.insert(format!("{body_class}::{CONSTRUCTOR}"));
        }
        for member in self.class_and_descendants(&body_class) {
            let shares_body = member == body_class
                || self.classes.get(&member).is_some_and(|info| {
                    info.method_impl_classes.get(CONSTRUCTOR) == Some(&body_class)
                });
            if shares_body {
                self.promote_descriptor_variadic_container_for_method(&member, CONSTRUCTOR, false);
            }
        }
    }

    /// Prepares an interface method, and every implementation of it, for a call that can fill
    /// its collector with string keys.
    pub(crate) fn prepare_interface_method_for_keyed_variadic_tail(
        &mut self,
        interface_name: &str,
        method_key: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        let Some(sig) = self
            .interfaces
            .get(interface_name)
            .and_then(|interface| interface.methods.get(method_key))
            .cloned()
        else {
            return;
        };
        let keys = self.call_variadic_tail_keys(&sig, args, env);
        if keys == VariadicTailKeys::Absent {
            return;
        }
        if let Some(sig) = self
            .interfaces
            .get_mut(interface_name)
            .and_then(|interface| interface.methods.get_mut(method_key))
        {
            crate::types::signatures::promote_variadic_to_descriptor_container(sig);
        }
        let implementers: Vec<String> = self
            .classes
            .iter()
            .filter(|(_, info)| info.interfaces.iter().any(|name| name == interface_name))
            .map(|(name, _)| name.clone())
            .collect();
        for class_name in implementers {
            self.promote_method_family_variadic_container(&class_name, method_key, keys);
        }
    }

    /// Moves the collector of `method_key` onto the hash-capable container in the topmost
    /// ancestor of `class_name` that has the method and in every class below that ancestor.
    /// Bodies whose tail certainly has string keys are marked for `keyed_variadic_body_type` too.
    fn promote_method_family_variadic_container(
        &mut self,
        class_name: &str,
        method_key: &str,
        keys: VariadicTailKeys,
    ) {
        let mut root = class_name.to_string();
        let mut visited = std::collections::HashSet::from([root.clone()]);
        while let Some(parent) = self.classes.get(&root).and_then(|info| info.parent.clone()) {
            if self.class_method_sig(&parent, method_key).is_none()
                || !visited.insert(parent.clone())
            {
                break;
            }
            root = parent;
        }
        for member in self.class_and_descendants(&root) {
            if keys == VariadicTailKeys::Present {
                self.keyed_variadic_collectors.insert(format!("{member}::{method_key}"));
            }
            for is_static in [false, true] {
                self.promote_descriptor_variadic_container_for_method(
                    &member, method_key, is_static,
                );
            }
        }
    }

    /// Returns a class's instance or static method signature by its folded method key.
    fn class_method_sig(&self, class_name: &str, method_key: &str) -> Option<&FunctionSig> {
        let info = self.classes.get(class_name)?;
        info.methods
            .get(method_key)
            .or_else(|| info.static_methods.get(method_key))
    }
}

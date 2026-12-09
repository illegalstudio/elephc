//! Purpose:
//! Resolves names embedded in expressions and callable targets.
//! Rewrites function, constant, class, method, enum, object, and instanceof references as needed.
//!
//! Called from:
//! - `crate::name_resolver::statements` and declaration resolvers.
//!
//! Key details:
//! - PHP builtin fallback applies to unqualified function calls without breaking explicit namespace references.
//! - Reads of global constants listed by `elephc_builtin_contract::global_constant_deprecation`
//!   become an inline `E_DEPRECATED` raise under the compile profile. Deprecated class
//!   constants are reported by EIR lowering, which knows the class hierarchy.

use std::cell::Cell;

use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{CallableTarget, Expr, ExprKind, InstanceOfTarget, StaticReceiver};
use crate::span::Span;

use super::names::{
    resolve_constant_name, resolve_function_name, resolve_function_reference, resolve_pointer_cast_target,
    resolve_special_or_class_name, resolve_type_expr, resolved_class_constant_name,
};
use super::statements::{resolve_params, resolve_stmt_list};
use super::{
    parse_callback_name, resolved_name, rewrite_callback_literal_args, Imports, Symbols,
};

thread_local! {
    /// Whether the expression currently being resolved must stay a constant expression.
    ///
    /// A deprecated global constant (`MT_RAND_PHP`, `DATE_RFC7231`) is rewritten to an inline
    /// deprecation on an ordinary read, but a
    /// constant initializer, default parameter, attribute argument, or switch label cannot
    /// contain a function call. Those sites resolve under this flag.
    static CONSTANT_EXPRESSION: Cell<bool> = const { Cell::new(false) };
}

/// Resolves `f` while marking its expressions as constant-expression children.
pub(super) fn with_constant_expression<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        /// Restores the enclosing constant-expression mode when this scope exits.
        fn drop(&mut self) {
            CONSTANT_EXPRESSION.with(|flag| flag.set(self.0));
        }
    }
    let previous = CONSTANT_EXPRESSION.with(|flag| flag.replace(true));
    let _reset = Reset(previous);
    f()
}

/// Reports whether the current resolution must remain a constant expression.
fn in_constant_expression() -> bool {
    CONSTANT_EXPRESSION.with(|flag| flag.get())
}

/// Returns the deprecation a read of the resolved global constant `name` raises under the
/// compile profile, if any (`MT_RAND_PHP`, `DATE_RFC7231`).
fn global_constant_read_deprecation(
    name: &crate::names::Name,
) -> Option<elephc_builtin_contract::ConstantDeprecation> {
    elephc_builtin_contract::global_constant_deprecation(name.as_str())
        .filter(|deprecation| deprecation.applies_to(crate::codegen_support::compile_php_version()))
}

/// Builds the expression PHP evaluates when the program reads a deprecated constant.
///
/// php-src emits `E_DEPRECATED` from the constant fetch itself, so the diagnostic has to
/// carry the read's own file and line. A prelude helper would report the helper's synthetic
/// span instead, hence the inline `__elephc_builtin_deprecated(...) ? value : value`: the call
/// runs at this expression's span, and both branches keep the constant's literal value so the
/// read still yields it whichever way a user error handler answers. The branches are literals
/// rather than the constant itself, which EIR lowering would report a second time.
fn deprecated_constant_read(span: Span, message: &str, value: ExprKind) -> ExprKind {
    let at = |kind| Expr { kind, span };
    ExprKind::Ternary {
        condition: Box::new(at(ExprKind::FunctionCall {
            name: resolved_name("__elephc_builtin_deprecated".to_string()),
            args: vec![at(ExprKind::StringLiteral(message.to_string()))],
        })),
        then_expr: Box::new(at(value.clone())),
        else_expr: Box::new(at(value)),
    }
}

/// Returns the value and deprecation text for a global Intl constant PHP 8.3 deprecates.
///
/// The Intl surface is injected later than name resolution, so these constants are not in
/// the builtin contract's predefined-constant table when `ConstRef` is rewritten here.
fn intl_deprecated_constant(name: &str) -> Option<(i64, &'static str)> {
    match name.trim_start_matches('\\') {
        "U_MULTIPLE_DECIMAL_SEPERATORS" => Some((
            65793,
            "Constant U_MULTIPLE_DECIMAL_SEPERATORS is deprecated since 8.3, use U_MULTIPLE_DECIMAL_SEPARATORS instead",
        )),
        _ => None,
    }
}

/// Builds the inline `trigger_error(...) ? value : value` read for one Intl deprecation.
fn intl_deprecated_value_read(value: i64, message: &str, span: Span) -> ExprKind {
    let at = |kind| Expr { kind, span };
    ExprKind::Ternary {
        condition: Box::new(at(ExprKind::FunctionCall {
            name: resolved_name("trigger_error".to_string()),
            args: vec![
                at(ExprKind::StringLiteral(message.to_string())),
                at(ExprKind::ConstRef(resolved_name(
                    "E_USER_DEPRECATED".to_string(),
                ))),
            ],
        })),
        then_expr: Box::new(at(ExprKind::IntLiteral(value))),
        else_expr: Box::new(at(ExprKind::IntLiteral(value))),
    }
}

/// Builds the read for a deprecated Intl global constant.
fn intl_deprecated_constant_read(name: &str, span: Span) -> Option<ExprKind> {
    let (value, message) = intl_deprecated_constant(name)?;
    Some(intl_deprecated_value_read(value, message, span))
}

/// Builds the read for a deprecated Intl class constant (`NumberFormatter::TYPE_CURRENCY`).
fn intl_deprecated_class_constant_read(
    class_name: &str,
    constant: &str,
    span: Span,
) -> Option<ExprKind> {
    match (class_name.trim_start_matches('\\'), constant) {
        ("NumberFormatter", "TYPE_CURRENCY") => Some(intl_deprecated_value_read(
            4,
            "Constant NumberFormatter::TYPE_CURRENCY is deprecated since 8.3",
            span,
        )),
        _ => None,
    }
}

/// Recursively resolves names in an expression, returning a new expression with
/// all name references rewritten according to namespace and import rules.
///
/// Handles function calls, class/constant references, instanceof targets, closures,
/// method calls, and all other expression variants. Unqualified names are resolved
/// against current_namespace and imports. PHP builtin fallback applies to function
/// names that remain unqualified after resolution.
pub(super) fn resolve_expr(
    expr: &Expr,
    current_namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Expr {
    let kind = match &expr.kind {
        ExprKind::Assignment { target, value, result_target, prelude, conditional_value_temp } => {
            ExprKind::Assignment {
                target: Box::new(resolve_expr(target, current_namespace, imports, symbols)),
                value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
                result_target: result_target.as_ref().map(|target|
                    Box::new(resolve_expr(target, current_namespace, imports, symbols))),
                prelude: resolve_stmt_list(prelude, current_namespace, imports, symbols)
                    .expect("name resolver bug: assignment prelude resolution failed"),
                conditional_value_temp: conditional_value_temp.clone(),
            }
        }
        ExprKind::BinaryOp { left, op, right } => ExprKind::BinaryOp {
            left: Box::new(resolve_expr(left, current_namespace, imports, symbols)),
            op: op.clone(),
            right: Box::new(resolve_expr(right, current_namespace, imports, symbols)),
        },
        ExprKind::InstanceOf { value, target } => ExprKind::InstanceOf {
            value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
            target: resolve_instanceof_target(target, current_namespace, imports, symbols),
        },
        ExprKind::Throw(inner) => {
            ExprKind::Throw(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::Clone(inner) => {
            ExprKind::Clone(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::Print(inner) => {
            ExprKind::Print(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::Not(inner) => {
            ExprKind::Not(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::Negate(inner) => {
            ExprKind::Negate(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::BitNot(inner) => {
            ExprKind::BitNot(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::ErrorSuppress(inner) => ExprKind::ErrorSuppress(Box::new(resolve_expr(
            inner,
            current_namespace,
            imports,
            symbols,
        ))),
        ExprKind::NullCoalesce { value, default } => ExprKind::NullCoalesce {
            value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
            default: Box::new(resolve_expr(default, current_namespace, imports, symbols)),
        },
        ExprKind::Pipe { value, callable } => ExprKind::Pipe {
            value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
            callable: Box::new(resolve_expr(callable, current_namespace, imports, symbols)),
        },
        ExprKind::FunctionCall { name, args } => {
            let mut function_name = resolve_function_reference(name, current_namespace, imports, symbols);
            // `ini_set("intl.*")` reaches the Intl prelude wrapper; declaring `ini_set` itself
            // would collide with the opcache/CLI wrapper when both preludes are injected. Its
            // alias `ini_alter()` takes the same route.
            let canonical = function_name.as_canonical().trim_start_matches('\\').to_string();
            if (canonical.eq_ignore_ascii_case("ini_set") || canonical.eq_ignore_ascii_case("ini_alter"))
                && args.first().is_some_and(|arg| matches!(
                    &arg.kind,
                    ExprKind::StringLiteral(option) if option.starts_with("intl.")
                ))
            {
                function_name = resolved_name("__elephc_intl_ini_set".to_string());
            }
            if function_name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("constant")
            {
                if let Some(Expr {
                    kind: ExprKind::StringLiteral(name),
                    ..
                }) = args.first()
                {
                    if let Some((class, constant)) = name.split_once("::") {
                        if let Some(read) = intl_deprecated_class_constant_read(class, constant, expr.span) {
                            return Expr {
                                kind: read,
                                span: expr.span,
                            };
                        }
                    }
                    if let Some(read) = intl_deprecated_constant_read(name, expr.span) {
                        return Expr {
                            kind: read,
                            span: expr.span,
                        };
                    }
                }
            }
            let resolved_args: Vec<Expr> = rewrite_callback_literal_args(
                &function_name,
                args,
                current_namespace,
                imports,
                symbols,
            )
            .into_iter()
            .map(|arg| resolve_expr(&arg, current_namespace, imports, symbols))
            .collect();
            // php accepts a seventh/eighth positional argument and reports php's own
            // "Too many arguments" from the entry point. The synthetic declaration has six
            // parameters, so route the overflow through the prelude helper that evaluates the
            // arguments (array literal preserves source order) and throws the same error.
            if function_name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("intlgregcal_create_instance")
                && resolved_args.len() > 6
                && resolved_args.iter().all(|arg| {
                    !matches!(
                        arg.kind,
                        ExprKind::NamedArg { .. } | ExprKind::Spread(_)
                    )
                })
            {
                return Expr {
                    kind: ExprKind::FunctionCall {
                        name: resolved_name(
                            "__elephc_intl_gregcal_create_instance_arity".to_string(),
                        ),
                        args: vec![Expr::new(ExprKind::ArrayLiteral(resolved_args), expr.span)],
                    },
                    span: expr.span,
                };
            }
            // `var_export($v, true)` / `var_export($v)` desugar to the prelude helper that
            // matches the mode's PHP return type exactly. This arm runs BEFORE the
            // `declares_function` guard below because the elephc prelude declares
            // `var_export` itself, so that guard would always block it; the rewrite carries
            // its own, stricter guard instead (see `rewrite_var_export_return_flag`).
            if let Some(rewritten) =
                rewrite_var_export_return_flag(&function_name, &resolved_args, symbols)
            {
                rewritten
            }
            // Procedural date/time aliases desugar to the equivalent OOP construction or method
            // call (e.g. date_create($s) -> new DateTime($s), date_diff($a, $b) -> $a->diff($b)).
            // Skip the rewrite when the resolved name is a user-declared function, so a
            // user-defined (e.g. namespaced `App\date_diff`) call is never hijacked.
            else if symbols.declares_function(&function_name) {
                ExprKind::FunctionCall {
                    name: function_name,
                    args: resolved_args,
                }
            } else if let Some(rewritten) =
                rewrite_date_procedural_alias(&function_name, &resolved_args)
            {
                rewritten
            } else if let Some(rewritten) =
                rewrite_random_procedural_alias(&function_name, &resolved_args)
            {
                rewritten
            } else if let Some(rewritten) =
                rewrite_hash_options_call(&function_name, &resolved_args, symbols)
            {
                rewritten
            } else if let Some(rewritten) =
                rewrite_hash_options_callback(&function_name, &resolved_args, symbols)
            {
                rewritten
            } else if let Some(rewritten) = rewrite_array_multisort(&function_name, &resolved_args) {
                rewritten
            } else if let Some(rewritten) = rewrite_compact(name, &resolved_args, symbols) {
                rewritten
            } else if let Some(rewritten) = rewrite_function_alias(name, &resolved_args, symbols) {
                rewritten
            } else if let Some(rewritten) =
                unwrap_call_user_func_array_references(&function_name, &resolved_args, symbols)
            {
                rewritten
            } else {
                ExprKind::FunctionCall {
                    name: function_name,
                    args: resolved_args,
                }
            }
        }
        ExprKind::ArrayLiteral(values) => ExprKind::ArrayLiteral(
            values
                .iter()
                .map(|value| resolve_expr(value, current_namespace, imports, symbols))
                .collect(),
        ),
        ExprKind::ArrayLiteralAssoc(values) => ExprKind::ArrayLiteralAssoc(
            values
                .iter()
                .map(|(key, value)| {
                    (
                        resolve_expr(key, current_namespace, imports, symbols),
                        resolve_expr(value, current_namespace, imports, symbols),
                    )
                })
                .collect(),
        ),
        ExprKind::ArrayReference(value) => ExprKind::ArrayReference(Box::new(resolve_expr(
            value,
            current_namespace,
            imports,
            symbols,
        ))),
        ExprKind::ArrayLiteralMixed(entries) => ExprKind::ArrayLiteralMixed(
            entries
                .iter()
                .map(|entry| entry.try_map_exprs::<std::convert::Infallible>(|value| {
                    Ok(resolve_expr(value, current_namespace, imports, symbols))
                }).unwrap())
                .collect(),
        ),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => ExprKind::Match {
            subject: Box::new(resolve_expr(subject, current_namespace, imports, symbols)),
            arms: arms
                .iter()
                .map(|(conds, value)| {
                    (
                        conds
                            .iter()
                            .map(|cond| resolve_expr(cond, current_namespace, imports, symbols))
                            .collect(),
                        resolve_expr(value, current_namespace, imports, symbols),
                    )
                })
                .collect(),
            default: default
                .as_ref()
                .map(|expr| Box::new(resolve_expr(expr, current_namespace, imports, symbols))),
        },
        ExprKind::ArrayAccess { array, index } => ExprKind::ArrayAccess {
            array: Box::new(resolve_expr(array, current_namespace, imports, symbols)),
            index: Box::new(resolve_expr(index, current_namespace, imports, symbols)),
        },
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => ExprKind::Ternary {
            condition: Box::new(resolve_expr(condition, current_namespace, imports, symbols)),
            then_expr: Box::new(resolve_expr(then_expr, current_namespace, imports, symbols)),
            else_expr: Box::new(resolve_expr(else_expr, current_namespace, imports, symbols)),
        },
        ExprKind::ShortTernary { value, default } => ExprKind::ShortTernary {
            value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
            default: Box::new(resolve_expr(default, current_namespace, imports, symbols)),
        },
        ExprKind::Cast { target, expr } => ExprKind::Cast {
            target: target.clone(),
            expr: Box::new(resolve_expr(expr, current_namespace, imports, symbols)),
        },
        ExprKind::Closure {
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
            is_arrow,
            is_static,
            captures,
            capture_refs,
            by_ref_return,
        } => ExprKind::Closure {
            params: resolve_params(params, current_namespace, imports, symbols),
            param_attributes: param_attributes.clone(),
            variadic: variadic.clone(),
            variadic_by_ref: *variadic_by_ref,
            variadic_type: variadic_type
                .as_ref()
                .map(|ty| resolve_type_expr(ty, current_namespace, imports, symbols)),
            return_type: return_type
                .as_ref()
                .map(|ty| resolve_type_expr(ty, current_namespace, imports, symbols)),
            body: resolve_stmt_list(body, current_namespace, imports, symbols)
                .expect("name resolver bug: closure body resolution failed"),
            is_arrow: *is_arrow,
            is_static: *is_static,
            by_ref_return: *by_ref_return,
            captures: captures.clone(),
            capture_refs: capture_refs.clone(),
        },
        ExprKind::Spread(inner) => {
            ExprKind::Spread(Box::new(resolve_expr(inner, current_namespace, imports, symbols)))
        }
        ExprKind::ClosureCall { var, args } => ExprKind::ClosureCall {
            var: var.clone(),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::ExprCall { callee, args } => ExprKind::ExprCall {
            callee: Box::new(resolve_expr(callee, current_namespace, imports, symbols)),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::ConstRef(name) => {
            let resolved = resolve_constant_name(name, current_namespace, imports, symbols);
            // An unqualified name this file cannot bind keeps php's global fallback: the
            // namespaced constant is tried first and the global one after it, so a constant only
            // another file (or the runtime) defines still resolves. See `Name::function_fallback`.
            let keeps_global_fallback = name.is_unqualified()
                && resolved.contains('\\')
                && !symbols.has_constant(&resolved)
                && name
                    .last_segment()
                    .is_none_or(|segment| !imports.constants.contains_key(segment));
            let resolved = resolved_name(resolved);
            let deprecated_read = (!in_constant_expression())
                .then(|| global_constant_read_deprecation(&resolved))
                .flatten()
                .and_then(|deprecation| {
                    let value = crate::types::predefined_constants::literal_of(
                        elephc_builtin_contract::lookup_constant(resolved.as_str())?.value,
                    )?;
                    Some(deprecated_constant_read(expr.span, deprecation.message, value))
                })
                .or_else(|| {
                    (!in_constant_expression())
                        .then(|| intl_deprecated_constant_read(&resolved.as_canonical(), expr.span))
                        .flatten()
                });
            deprecated_read.unwrap_or_else(|| {
                ExprKind::ConstRef(if keeps_global_fallback {
                    resolved.with_function_fallback()
                } else {
                    resolved
                })
            })
        }
        // `new Box<int>(...)`. Both halves need resolving and the CATCH-ALL below would resolve
        // neither: the class type has to canonicalize to the same name the declaration does or
        // no template matches it, and the constructor arguments are ordinary expressions that
        // may name imported classes of their own.
        ExprKind::NewGeneric { class_type, args } => ExprKind::NewGeneric {
            class_type: resolve_type_expr(class_type, current_namespace, imports, symbols),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::NewObject { class_name, args } => {
            let class_name = resolved_name(resolve_special_or_class_name(
                class_name,
                current_namespace,
                imports,
                symbols,
            ));
            // `new ReflectionClass('Alias')` reflects the one class an alias names.
            let names_class_argument = matches!(
                class_name.as_canonical().trim_start_matches('\\').to_ascii_lowercase().as_str(),
                "reflectionclass" | "reflectionobject" | "reflectionenum" | "reflectionmethod"
                    | "reflectionproperty" | "reflectionclassconstant"
            );
            ExprKind::NewObject {
                class_name,
                args: args
                    .iter()
                    .enumerate()
                    .map(|(idx, arg)| {
                        let arg = resolve_expr(arg, current_namespace, imports, symbols);
                        if idx == 0 && names_class_argument {
                            if let Some(rewritten) = super::alias_class_literal(symbols, &arg, false) {
                                return rewritten;
                            }
                        }
                        arg
                    })
                    .collect(),
            }
        }
        // `new $class(Foo::class)`: the arguments are ordinary expressions in the enclosing
        // namespace. They were left untouched, so a `::class` argument lost its namespace and
        // Laravel's `new $collection(...)`/`new $cls(PostResource::class)` handed the callee
        // `PostResource` instead of `App\Http\Resources\PostResource`.
        ExprKind::NewDynamic { name_expr, args } => ExprKind::NewDynamic {
            name_expr: Box::new(resolve_expr(name_expr, current_namespace, imports, symbols)),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::PropertyAccess { object, property } => ExprKind::PropertyAccess {
            object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
            property: property.clone(),
        },
        ExprKind::DynamicPropertyAccess { object, property } => {
            ExprKind::DynamicPropertyAccess {
                object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
                property: Box::new(resolve_expr(property, current_namespace, imports, symbols)),
            }
        }
        ExprKind::NullsafePropertyAccess { object, property } => {
            ExprKind::NullsafePropertyAccess {
                object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
                property: property.clone(),
            }
        }
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            ExprKind::NullsafeDynamicPropertyAccess {
                object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
                property: Box::new(resolve_expr(property, current_namespace, imports, symbols)),
            }
        }
        ExprKind::StaticPropertyAccess { receiver, property } => ExprKind::StaticPropertyAccess {
            receiver: match receiver {
                StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                    resolve_special_or_class_name(name, current_namespace, imports, symbols),
                )),
                // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
            },
            property: property.clone(),
        },
        ExprKind::ClassConstant { receiver } => ExprKind::ClassConstant {
            receiver: match receiver {
                StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                    resolved_class_constant_name(name, current_namespace, imports),
                )),
                // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
            },
        },
        ExprKind::ObjectClassName { object } => ExprKind::ObjectClassName {
            object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
        },
        ExprKind::ScopedConstantAccess { receiver, name } => {
            let resolved_receiver = match receiver {
                StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                    resolve_special_or_class_name(name, current_namespace, imports, symbols),
                )),
                // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
            };
            if !in_constant_expression() {
                if let StaticReceiver::Named(class) = &resolved_receiver {
                    if let Some(read) =
                        intl_deprecated_class_constant_read(
                            class.as_canonical().as_str(),
                            name,
                            expr.span,
                        )
                    {
                        return Expr { kind: read, span: expr.span };
                    }
                }
            }
            ExprKind::ScopedConstantAccess {
                receiver: resolved_receiver,
                name: name.clone(),
            }
        }
        ExprKind::DynamicScopedConstantAccess { receiver, name } => {
            ExprKind::DynamicScopedConstantAccess {
                receiver: Box::new(resolve_expr(receiver, current_namespace, imports, symbols)),
                name: name.clone(),
            }
        }
        ExprKind::NewScopedObject { receiver, args } => ExprKind::NewScopedObject {
            receiver: match receiver {
                StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                    resolve_special_or_class_name(name, current_namespace, imports, symbols),
                )),
                // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
            },
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::MethodCall { object, method, args } => ExprKind::MethodCall {
            object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
            method: super::generic_calls::resolve_method_reference(
                method, current_namespace, imports, symbols, false,
            ),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::NullsafeMethodCall { object, method, args } => ExprKind::NullsafeMethodCall {
            object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
            method: super::generic_calls::resolve_method_reference(
                method, current_namespace, imports, symbols, false,
            ),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => ExprKind::NullsafeDynamicMethodCall {
            object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
            method: Box::new(resolve_expr(method, current_namespace, imports, symbols)),
            args: args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect(),
        },
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => {
            let resolved_receiver = match receiver {
                StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                    resolve_special_or_class_name(name, current_namespace, imports, symbols),
                )),
                // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
            };
            // Keep the source spelling: dispatch lookups fold case at lookup
            // time, and `__callStatic` must receive the as-written name.
            let method_key = php_symbol_key(method);
            let resolved_args: Vec<Expr> = args
                .iter()
                .map(|arg| resolve_expr(arg, current_namespace, imports, symbols))
                .collect();
            // DateTimeZone::listIdentifiers([$group[, $country]]) desugars to the
            // injected __elephc_list_identifiers free function (mirrors the
            // timezone_identifiers_list arm in rewrite_date_procedural_alias): a
            // function's flow-inferred array<string> return keeps its element type,
            // so in_array works on the filtered result, where the synthetic method
            // would yield scalar mixed and regress in_array.
            if method_key == "listidentifiers"
                && resolved_args.len() <= 2
                && matches!(
                    &resolved_receiver,
                    StaticReceiver::Named(name)
                        if name.last_segment().is_some_and(|seg| seg.eq_ignore_ascii_case("DateTimeZone"))
                            && !symbols.declares_class_like(&name.as_canonical())
                )
            {
                ExprKind::FunctionCall {
                    name: resolved_name("__elephc_list_identifiers".to_string()),
                    args: resolved_args,
                }
            } else if let Some(rewritten) = (method_key == "fromcallable"
                && resolved_args.len() == 1
                && matches!(
                    &resolved_receiver,
                    StaticReceiver::Named(name)
                        if name.last_segment().is_some_and(|segment| segment.eq_ignore_ascii_case("Closure"))
                            && !symbols.declares_class_like(&name.as_canonical())
                ))
            .then(|| {
                closure_from_literal_callable(
                    &resolved_args[0],
                    current_namespace,
                    imports,
                    symbols,
                )
            })
            .flatten()
            {
                rewritten
            } else {
                ExprKind::StaticMethodCall {
                    receiver: resolved_receiver,
                    method: super::generic_calls::resolve_method_reference(
                        method, current_namespace, imports, symbols, false,
                    ),
                    args: resolved_args,
                }
            }
        }
        ExprKind::FirstClassCallable(target) => ExprKind::FirstClassCallable(match target {
            CallableTarget::Function(name) => {
                let resolved =
                    resolve_function_reference(name, current_namespace, imports, symbols);
                if is_array_rand_function(&resolved) && !symbols.declares_function(&resolved) {
                    CallableTarget::Function(resolved_name(
                        "__elephc_array_rand".to_string(),
                    ))
                } else if let Some(helper) = options_callable_helper(&resolved, symbols) {
                    // `hash(...)` / `hash_file(...)` accept `$options` like a direct call does.
                    CallableTarget::Function(resolved_name(helper.to_string()))
                } else {
                    CallableTarget::Function(resolved)
                }
            }
            CallableTarget::StaticMethod { receiver, method } => CallableTarget::StaticMethod {
                receiver: match receiver {
                    StaticReceiver::Named(name) => StaticReceiver::Named(resolved_name(
                        resolve_special_or_class_name(name, current_namespace, imports, symbols),
                    )),
                    // A generic receiver's type arguments name classes and must canonicalize
                // the same way the declaration does, or no template matches it.
                StaticReceiver::Generic(class_type) => StaticReceiver::Generic(
                    resolve_type_expr(class_type, current_namespace, imports, symbols),
                ),
                _ => receiver.clone(),
                },
                method: super::generic_calls::resolve_method_reference(
                    method, current_namespace, imports, symbols, true,
                ),
            },
            CallableTarget::Method { object, method } => CallableTarget::Method {
                object: Box::new(resolve_expr(object, current_namespace, imports, symbols)),
                method: super::generic_calls::resolve_method_reference(
                    method, current_namespace, imports, symbols, true,
                ),
            },
        }),
        ExprKind::PtrCast { target_type, expr } => ExprKind::PtrCast {
            target_type: resolve_pointer_cast_target(target_type, current_namespace, imports, symbols),
            expr: Box::new(resolve_expr(expr, current_namespace, imports, symbols)),
        },
        ExprKind::BufferNew { element_type, len } => ExprKind::BufferNew {
            element_type: resolve_type_expr(element_type, current_namespace, imports, symbols),
            len: Box::new(resolve_expr(len, current_namespace, imports, symbols)),
        },
        ExprKind::Yield { key, value } => ExprKind::Yield {
            key: key.as_ref().map(|key| {
                Box::new(resolve_expr(key, current_namespace, imports, symbols))
            }),
            value: value.as_ref().map(|value| {
                Box::new(resolve_expr(value, current_namespace, imports, symbols))
            }),
        },
        ExprKind::YieldFrom(inner) => ExprKind::YieldFrom(Box::new(resolve_expr(
            inner,
            current_namespace,
            imports,
            symbols,
        ))),
        // A named argument wraps its value expression — without this arm the value escaped
        // resolution entirely, so e.g. `new self(url: new Url('/'))` left the imported `Url`
        // alias unresolved ("Undefined class: Url").
        ExprKind::NamedArg { name, value } => ExprKind::NamedArg {
            name: name.clone(),
            value: Box::new(resolve_expr(value, current_namespace, imports, symbols)),
        },
        _ => expr.kind.clone(),
    };
    Expr::new(kind, expr.span)
}

/// Resolves the target of an instanceof expression.
///
/// If the target is a bare name, it is rewritten using resolve_special_or_class_name
/// to apply namespace/use rules. Expression targets are recursively resolved.
fn resolve_instanceof_target(
    target: &InstanceOfTarget,
    current_namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> InstanceOfTarget {
    match target {
        InstanceOfTarget::Name(name) => InstanceOfTarget::Name(resolved_name(
            resolve_special_or_class_name(name, current_namespace, imports, symbols),
        )),
        // The type arguments name classes and must canonicalize the same way the declaration
        // does, or no template matches the mention.
        InstanceOfTarget::Generic(class_type) => InstanceOfTarget::Generic(resolve_type_expr(
            class_type,
            current_namespace,
            imports,
            symbols,
        )),
        InstanceOfTarget::Expr(expr) => InstanceOfTarget::Expr(Box::new(resolve_expr(
            expr,
            current_namespace,
            imports,
            symbols,
        ))),
    }
}

/// Splits a `var_export` argument list into its `$value` and `$return` expressions, accepting
/// both the positional and the PHP 8 named-argument spellings.
///
/// Returns `None` for anything that is not a well-formed, STATICALLY COUNTABLE `var_export`
/// argument list (an unknown parameter name, a missing `$value`, more than two arguments, or a
/// `...$args` spread whose element count and `$return` value are unknown here), so the caller
/// leaves such a call untouched and the ordinary arity/type diagnostics still fire on the real
/// function.
fn var_export_call_arguments<'a>(args: &'a [Expr]) -> Option<(&'a Expr, Option<&'a Expr>)> {
    let mut value: Option<&Expr> = None;
    let mut flag: Option<&Expr> = None;
    let mut positional = 0usize;
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value: inner } => match name.as_str() {
                "value" if value.is_none() => value = Some(inner),
                "return" if flag.is_none() => flag = Some(inner),
                _ => return None,
            },
            // A spread contributes an unknown number of arguments, so neither the `$value`
            // position nor the `$return` flag can be read off the call site.
            ExprKind::Spread(_) => return None,
            _ => {
                match positional {
                    0 if value.is_none() => value = Some(arg),
                    1 if flag.is_none() => flag = Some(arg),
                    _ => return None,
                }
                positional += 1;
            }
        }
    }
    value.map(|value| (value, flag))
}

/// Rewrites a `var_export()` call whose `$return` flag is a literal onto the prelude helper whose
/// inferred return type matches that mode exactly, or returns `None` to leave the call alone.
///
/// WHY THIS EXISTS. `var_export` is injected as elephc-PHP (`crate::var_export_prelude`), and its
/// single body has to serve both PHP modes: `return $rendered;` in return mode and `return null;`
/// in echo mode. Since `wider_type` stopped resolving `Void` away (so an unhinted function that
/// can return null infers `Union([T, Void])`, which `?string` and ternary/match joins already
/// produced), the inferred type of EVERY `var_export` call became `string|null`. That is honest
/// for a runtime flag but wrong for a literal one, and it broke the common
/// `function f(): string { return var_export($x, true); }` with
/// "return type expects Str, got Union([Str, Void])".
///
/// This is the same flag-aware treatment `print_r` gets from
/// `crate::builtins::io::print_r::check`, applied one layer up because `var_export` is a PHP
/// function rather than a registry builtin: rather than *asserting* a narrower type at the call
/// site (which would contradict the boxed `Mixed` the callee actually returns), the call is
/// retargeted at a helper that genuinely returns that type.
///
/// - `var_export($v, true)` → `__elephc_var_export_str($v, 0)`, declared `: string`.
/// - `var_export($v)` / `var_export($v, false)` → `__elephc_var_export_echo($v)`, which prints and
///   returns `null` (elephc `Void`), matching reference PHP 8.5.6.
/// - A runtime `$return` flag keeps the real `var_export`, whose `Union([Str, Void])` IS the
///   honest `string|null` PHP documents; the mode is then selected at run time by the `if` in the
///   prelude body rather than guessed here.
///
/// GUARD, in two halves — the caller cannot use its usual `symbols.declares_function` check here,
/// because the prelude declares `var_export` itself.
///
/// 1. The name must have resolved to the GLOBAL `var_export`, i.e. carry no namespace qualifier.
///    Matching the last segment the way `rewrite_date_procedural_alias` does would hijack a
///    user's `App\var_export`, which resolves to `App\var_export` and is a different function.
/// 2. The prelude's internal helper must be declared. `inject_if_used` skips injection entirely
///    when the program declares its own global `var_export`, so a declared
///    `__elephc_var_export_str` means "the elephc prelude owns this name" and its absence means a
///    user definition (or no definition at all) must be left alone.
fn rewrite_var_export_return_flag(
    name: &str,
    args: &[Expr],
    symbols: &Symbols,
) -> Option<ExprKind> {
    let global = name.trim_start_matches('\\');
    if global.contains('\\')
        || !global.eq_ignore_ascii_case("var_export")
        || !symbols.declares_function(crate::var_export_prelude::RENDER_HELPER)
    {
        return None;
    }
    let (value, flag) = var_export_call_arguments(args)?;
    match flag.map(|flag| &flag.kind) {
        None | Some(ExprKind::BoolLiteral(false)) => Some(ExprKind::FunctionCall {
            name: resolved_name(crate::var_export_prelude::ECHO_HELPER.to_string()),
            args: vec![value.clone()],
        }),
        Some(ExprKind::BoolLiteral(true)) => Some(ExprKind::FunctionCall {
            name: resolved_name(crate::var_export_prelude::RENDER_HELPER.to_string()),
            args: vec![
                value.clone(),
                Expr::new(ExprKind::IntLiteral(0), value.span),
            ],
        }),
        Some(_) => None,
    }
}


/// Rewrites `array_rand()` onto the random prelude's multi-key implementation.
///
/// The builtin `array_rand` remains the eval/first-class-callable entry point and keeps its
/// one-argument registry signature, but AOT direct calls need PHP's two-argument form and
/// associative-key support. The prelude helper implements both on the same seeded global
/// Mt19937 state, so `mt_srand()`/`array_rand()` stay stream-compatible with
/// `Randomizer::pickArrayKeys()`.
fn rewrite_random_procedural_alias(name: &str, args: &[Expr]) -> Option<ExprKind> {
    if !is_array_rand_function(name) {
        return None;
    }
    // Only PHP's 1-2 positional forms reach the helper. Any other statically known count
    // keeps the registry builtin's own user-facing arity diagnostic (`array_rand() takes 1
    // or 2 arguments`) instead of naming this internal shim. Spreads and named arguments
    // have no static count, so they always take the helper.
    let statically_counted = !args
        .iter()
        .any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }));
    if statically_counted && !(1..=2).contains(&args.len()) {
        return None;
    }
    Some(ExprKind::FunctionCall {
        name: resolved_name("__elephc_array_rand".to_string()),
        args: args.to_vec(),
    })
}

/// Renames a `hash()` / `hash_file()` call that passes `$options` to the hash prelude
/// helper implementing that form.
///
/// The native builtins keep the three-argument shape their runtime helpers implement.
/// The `seed` and `secret` options need an incremental context, which the prelude helper
/// opens; it takes the same parameter names, so positional, named and spread arguments
/// carry over unchanged. `crate::hash_prelude::call_passes_options` is the predicate the
/// prelude's own detection uses, and the `declares_function` guard keeps a program that
/// was compiled without the prelude on the builtin's arity diagnostic. A call with more
/// argument expressions than PHP declares also stays on the builtin, so its arity error
/// names `hash()` rather than the internal helper. A spread is one expression whatever
/// its length: the helper counts the arguments it received and raises PHP's
/// `ArgumentCountError` under the public name.
fn rewrite_hash_options_call(name: &str, args: &[Expr], symbols: &Symbols) -> Option<ExprKind> {
    let global = name.trim_start_matches('\\');
    let helper = crate::hash_prelude::options_helper(global)?;
    if !crate::hash_prelude::call_passes_options(args)
        || args.len() > crate::hash_prelude::HASH_PARAM_COUNT
        || !symbols.declares_function(helper)
    {
        return None;
    }
    Some(ExprKind::FunctionCall {
        name: resolved_name(helper.to_string()),
        args: args.to_vec(),
    })
}

/// Renames the literal callback of `call_user_func('hash', ...)` / `call_user_func_array('hash_file', ...)`
/// to the prelude helper, so `$options` reaches the call through a callable like it does through a
/// direct call. Only a literal global name is renamed, and only when the prelude is declared; the
/// callback's name is not observable through the call.
fn rewrite_hash_options_callback(name: &str, args: &[Expr], symbols: &Symbols) -> Option<ExprKind> {
    let callee = name.trim_start_matches('\\');
    if !callee.eq_ignore_ascii_case("call_user_func") && !callee.eq_ignore_ascii_case("call_user_func_array") {
        return None;
    }
    let first = args.first()?;
    let ExprKind::StringLiteral(literal) = &first.kind else { return None };
    let helper = crate::hash_prelude::options_helper(literal.trim_start_matches('\\'))?;
    if !symbols.declares_function(helper) {
        return None;
    }
    let mut renamed = args.to_vec();
    renamed[0] = Expr::new(ExprKind::StringLiteral(helper.to_string()), first.span);
    Some(ExprKind::FunctionCall { name: resolved_name(callee.to_string()), args: renamed })
}

/// The prelude helper a first-class callable over the global one-shot hash builtin is built
/// from, so that a callable over it passes `$options` like php.
///
/// `None` when the name is not the global builtin or the prelude is not declared.
fn options_callable_helper(resolved: &Name, symbols: &Symbols) -> Option<&'static str> {
    let helper = crate::hash_prelude::options_helper(resolved.as_str().trim_start_matches('\\'))?;
    symbols.declares_function(helper).then_some(helper)
}

/// Desugars `array_multisort()` calls the native two-array helper cannot answer (anything but
/// exactly two plain variables) into `__elephc_array_multisort($spec, ...$storage)`.
///
/// php-src reads each argument as either an array (taken by reference when it names storage) or a
/// sort flag, deciding when the call runs. The written call decides the split here: an argument
/// that names storage (a variable, element, or property) goes to the by-reference tail, and the
/// `$spec` entry for it is `null`; any other argument (a flag constant, a literal, a call result)
/// is the `$spec` entry itself. A variable holding a flag still works: the helper treats an integer
/// found in the tail as a flag.
fn rewrite_array_multisort(name: &str, args: &[Expr]) -> Option<ExprKind> {
    if !name.trim_start_matches('\\').eq_ignore_ascii_case("array_multisort") || args.is_empty() {
        return None;
    }
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. })) {
        return None;
    }
    let names_storage = |arg: &Expr| {
        matches!(
            arg.kind,
            ExprKind::Variable(_)
                | ExprKind::ArrayAccess { .. }
                | ExprKind::PropertyAccess { .. }
                | ExprKind::StaticPropertyAccess { .. }
        )
    };
    // Two variables or properties go to the builtin, which sorts them natively when both are
    // integer arrays (or both boxed) and otherwise redirects to the helper once their types are
    // known (`compat_preludes`). An element has no local storage the native helper could rewrite.
    if args.len() == 2
        && args.iter().all(|arg| {
            matches!(arg.kind, ExprKind::Variable(_) | ExprKind::PropertyAccess { .. })
        })
    {
        return None;
    }
    let span = args[0].span;
    let spec = args
        .iter()
        .map(|arg| {
            if names_storage(arg) {
                Expr::new(ExprKind::Null, arg.span)
            } else {
                arg.clone()
            }
        })
        .collect();
    let mut call_args = vec![Expr::new(ExprKind::ArrayLiteral(spec), span)];
    call_args.extend(args.iter().filter(|arg| names_storage(arg)).cloned());
    Some(ExprKind::FunctionCall {
        name: resolved_name("__elephc_array_multisort".to_string()),
        args: call_args,
    })
}

/// Returns whether a resolved function reference is PHP's global `array_rand`.
fn is_array_rand_function(name: &str) -> bool {
    name.trim_start_matches('\\').eq_ignore_ascii_case("array_rand")
}

/// Rewrites a procedural date/time alias call into the equivalent OOP expression, or returns `None`
/// when the function name (matched case-insensitively on its last segment) or its arity does not
/// correspond to a known alias. This maps PHP's procedural date API onto elephc's OOP classes
/// before type checking, so `date_create($s)` becomes `new DateTime($s)`, `date_diff($a, $b)`
/// becomes `$a->diff($b)`, and so on.
/// Desugars `compact('a', ['b', 'c'])` with literal names to `['a' => $a ?? null, ...]`.
///
/// `compact()` reads the CALLER's variables by name, which compiled code has no table for, so a
/// call reached nothing (`Call to undefined function compact()`), and Laravel controllers build
/// every view's data with it. Spelled out as reads, the variables stay visible to the checker,
/// the optimizer and lowering, so a store only `compact` reads is not dead. An UNDEFINED name
/// must be left out with php's `compact(): Undefined variable $a` warning, which only lowering
/// can decide (`crate::ir_lower::local_definedness`): it recognizes the entries this rewrite
/// builds with [`compact_entry_variable`]. Duplicate names collapse to one key as in php. A name
/// that is not a literal (`compact($n)`) keeps the call.
fn rewrite_compact(name: &crate::names::Name, args: &[Expr], symbols: &Symbols) -> Option<ExprKind> {
    if !(name.is_unqualified() || name.is_fully_qualified())
        || !name
            .last_segment()
            .is_some_and(|segment| segment.eq_ignore_ascii_case("compact"))
        || symbols.declares_function("compact")
        || args.is_empty()
    {
        return None;
    }
    fn collect(expr: &Expr, names: &mut Vec<String>) -> bool {
        match &expr.kind {
            ExprKind::StringLiteral(value) => {
                if !names.contains(value) {
                    names.push(value.clone());
                }
                true
            }
            ExprKind::ArrayLiteral(items) => items.iter().all(|item| collect(item, names)),
            _ => false,
        }
    }
    let mut names = Vec::new();
    if !args.iter().all(|arg| collect(arg, &mut names)) {
        return None;
    }
    let span = args[0].span;
    Some(ExprKind::ArrayLiteralAssoc(
        names
            .into_iter()
            .map(|variable| {
                let read = Expr::new(
                    ExprKind::NullCoalesce {
                        value: Box::new(Expr::new(ExprKind::Variable(variable.clone()), span)),
                        default: Box::new(Expr::new(ExprKind::Null, span)),
                    },
                    span,
                );
                (Expr::new(ExprKind::StringLiteral(variable), span), read)
            })
            .collect(),
    ))
}

/// Returns the variable a `compact()` entry built by [`rewrite_compact`] reads, or `None` for any
/// other array entry.
///
/// The rewrite gives the key, the `??`, its variable and its `null` default ONE span, the span
/// of the call's first argument. Source code cannot produce that: four distinct
/// tokens never share one position. So the shape plus the shared span identifies the entry,
/// and a hand-written `['a' => $a ?? null]` keeps ordinary `??` semantics.
pub(crate) fn compact_entry_variable<'a>(key: &'a Expr, value: &'a Expr) -> Option<&'a str> {
    let ExprKind::StringLiteral(key_name) = &key.kind else {
        return None;
    };
    let ExprKind::NullCoalesce { value: read, default } = &value.kind else {
        return None;
    };
    let ExprKind::Variable(name) = &read.kind else {
        return None;
    };
    (name == key_name
        && matches!(default.kind, ExprKind::Null)
        && value.span == key.span
        && read.span == key.span
        && default.span == key.span)
        .then_some(name.as_str())
}

fn rewrite_date_procedural_alias(
    name: &str,
    args: &[Expr],
) -> Option<ExprKind> {
    let bare = name
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let method = |obj: usize, m: &str, rest: &[usize]| ExprKind::MethodCall {
        object: Box::new(args[obj].clone()),
        method: m.to_string(),
        args: rest.iter().map(|&i| args[i].clone()).collect(),
    };
    let new_object = |class: &str| ExprKind::NewObject {
        class_name: crate::names::Name::unqualified(class),
        args: args.to_vec(),
    };
    let static_call = |class: &str, m: &str| ExprKind::StaticMethodCall {
        // Mirror the StaticMethodCall resolution arm, which this rewrite output bypasses (it is
        // final, not re-resolved): canonicalize the receiver to its fully-qualified form and key the
        // method name with `php_symbol_key` for PHP's case-insensitive method lookup. Without both,
        // the static-method lookup misses and reports "Undefined method".
        receiver: StaticReceiver::Named(resolved_name(class.to_string())),
        method: php_symbol_key(m),
        args: args.to_vec(),
    };
    match bare.as_str() {
        // idate($fmt[, $ts]) returns the integer value of a single date() specifier; it is exactly
        // `intval(date($fmt[, $ts]))` for every integer-yielding specifier, so desugar to that and
        // reuse the existing date()/intval() codegen rather than a dedicated builtin.
        "idate" if args.len() == 1 || args.len() == 2 => {
            let date_call = Expr::new(
                ExprKind::FunctionCall {
                    name: resolved_name("date".to_string()),
                    args: args.to_vec(),
                },
                args[0].span,
            );
            Some(ExprKind::FunctionCall {
                name: resolved_name("intval".to_string()),
                args: vec![date_call],
            })
        }
        // mktime()/gmmktime() (PHP 8.0+): every argument is optional; omitted ones default to the
        // corresponding component of the current local (mktime) or UTC (gmmktime) time. Desugar to the
        // internal `__elephc_mktime_raw`/`__elephc_gmmktime_raw` builtins (which keep the fixed 6-int
        // runtime ABI), filling each omitted slot with `intval(date("G"|"i"|"s"|"n"|"j"|"Y"))` (or
        // `gmdate` for gmmktime) so the runtime always receives six integers. Up to 6 args pass through
        // verbatim; more than 6 falls through to the arity diagnostic. The `int|false` failure path
        // PHP can return for out-of-range inputs is not modeled — elephc's runtime always yields a
        // normalized timestamp — so the return stays `int`.
        "mktime" | "gmmktime" if args.len() <= 6 => {
            let is_gm = bare == "gmmktime";
            let date_fn = if is_gm { "gmdate" } else { "date" };
            let specs = ["G", "i", "s", "n", "j", "Y"];
            let mut full: Vec<Expr> = Vec::with_capacity(6);
            for i in 0..6 {
                full.push(match args.get(i) {
                    Some(a) => a.clone(),
                    None => {
                        let span = crate::span::Span::dummy();
                        let date_call = Expr::new(
                            ExprKind::FunctionCall {
                                name: resolved_name(date_fn.to_string()),
                                args: vec![Expr::new(
                                    ExprKind::StringLiteral(specs[i].to_string()),
                                    span,
                                )],
                            },
                            span,
                        );
                        Expr::new(
                            ExprKind::FunctionCall {
                                name: resolved_name("intval".to_string()),
                                args: vec![date_call],
                            },
                            span,
                        )
                    }
                });
            }
            let raw_name = if is_gm { "__elephc_gmmktime_raw" } else { "__elephc_mktime_raw" };
            Some(ExprKind::FunctionCall {
                name: resolved_name(raw_name.to_string()),
                args: full,
            })
        }
        // `date_create()` answers `false` for a string it cannot parse, where `new DateTime` throws.
        "date_create" if args.len() <= 2 => Some(static_call("DateTime", "__elephc_date_create")),
        "date_create_immutable" if args.len() <= 2 => {
            Some(static_call("DateTimeImmutable", "__elephc_date_create"))
        }
        "date_create_from_format" if args.len() == 2 || args.len() == 3 => {
            Some(static_call("DateTime", "createFromFormat"))
        }
        "date_create_immutable_from_format" if args.len() == 2 || args.len() == 3 => {
            Some(static_call("DateTimeImmutable", "createFromFormat"))
        }
        "date_parse_from_format" if args.len() == 2 => {
            Some(static_call("DateTime", "__elephc_date_parse_from_format"))
        }
        "date_parse" if args.len() == 1 => Some(static_call("DateTime", "__elephc_date_parse")),
        "date_sun_info" if args.len() == 3 => {
            Some(static_call("DateTime", "__elephc_date_sun_info"))
        }
        "strptime" if args.len() == 2 => Some(static_call("DateTime", "__elephc_strptime")),
        "timezone_name_from_abbr" if (1..=3).contains(&args.len()) => {
            Some(static_call("DateTime", "__elephc_timezone_name_from_abbr"))
        }
        // ---- ext/calendar: pure Serial-Day-Number conversions desugar to DateTime helpers ----
        "cal_to_jd" if args.len() == 4 => Some(static_call("DateTime", "__elephc_cal_to_jd")),
        "cal_from_jd" if args.len() == 2 => Some(static_call("DateTime", "__elephc_cal_from_jd")),
        "cal_days_in_month" if args.len() == 3 => {
            Some(static_call("DateTime", "__elephc_cal_days_in_month"))
        }
        "cal_info" if args.len() <= 1 => Some(static_call("DateTime", "__elephc_cal_info")),
        "gregoriantojd" if args.len() == 3 => {
            Some(static_call("DateTime", "__elephc_gregoriantojd"))
        }
        "jdtogregorian" if args.len() == 1 => {
            Some(static_call("DateTime", "__elephc_jdtogregorian"))
        }
        "juliantojd" if args.len() == 3 => Some(static_call("DateTime", "__elephc_juliantojd")),
        "jdtojulian" if args.len() == 1 => Some(static_call("DateTime", "__elephc_jdtojulian")),
        "frenchtojd" if args.len() == 3 => Some(static_call("DateTime", "__elephc_frenchtojd")),
        "jdtofrench" if args.len() == 1 => Some(static_call("DateTime", "__elephc_jdtofrench")),
        "jewishtojd" if args.len() == 3 => Some(static_call("DateTime", "__elephc_jewishtojd")),
        "jdtojewish" if (1..=3).contains(&args.len()) => {
            Some(static_call("DateTime", "__elephc_jdtojewish"))
        }
        "jddayofweek" if (1..=2).contains(&args.len()) => {
            Some(static_call("DateTime", "__elephc_jddayofweek"))
        }
        "jdmonthname" if args.len() == 2 => Some(static_call("DateTime", "__elephc_jdmonthname")),
        "jdtounix" if args.len() == 1 => Some(static_call("DateTime", "__elephc_jdtounix")),
        // unixtojd($timestamp = time()) — an omitted argument means "now", which is distinct
        // from an explicit 0 (the epoch), so the current time is injected only when omitted.
        "unixtojd" if args.len() <= 1 => {
            let call_args = if args.is_empty() {
                vec![Expr::new(
                    ExprKind::FunctionCall {
                        name: resolved_name("time".to_string()),
                        args: Vec::new(),
                    },
                    crate::span::Span::dummy(),
                )]
            } else {
                vec![args[0].clone()]
            };
            Some(ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(resolved_name("DateTime".to_string())),
                method: php_symbol_key("__elephc_unixtojd"),
                args: call_args,
            })
        }
        // easter_days()/easter_date() default the year to the current year when omitted.
        "easter_days" | "easter_date" if args.len() <= 2 => {
            let method = if bare == "easter_date" {
                "__elephc_easter_date"
            } else {
                "__elephc_easter_days"
            };
            let mut call_args = Vec::new();
            if args.is_empty() {
                // (int) date("Y") — the current calendar year.
                let dummy = crate::span::Span::dummy();
                let year_str = Expr::new(ExprKind::StringLiteral("Y".to_string()), dummy);
                let date_call = Expr::new(
                    ExprKind::FunctionCall {
                        name: resolved_name("date".to_string()),
                        args: vec![year_str],
                    },
                    dummy,
                );
                call_args.push(Expr::new(
                    ExprKind::FunctionCall {
                        name: resolved_name("intval".to_string()),
                        args: vec![date_call],
                    },
                    dummy,
                ));
            } else {
                call_args.extend(args.iter().cloned());
            }
            Some(ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(resolved_name("DateTime".to_string())),
                method: php_symbol_key(method),
                args: call_args,
            })
        }
        // date_sunrise($ts, ...) / date_sunset($ts, ...) -> DateTime::__elephc_date_sunfunc, with a
        // leading $which flag (0 = sunrise, 1 = sunset) prepended to the user's arguments. The
        // synthetic method supplies ini defaults for any optional latitude/longitude/zenith/offset.
        "date_sunrise" | "date_sunset" if (1..=6).contains(&args.len()) => {
            let which = if bare == "date_sunset" { 1 } else { 0 };
            let span = args[0].span;
            let mut call_args = vec![Expr::new(ExprKind::IntLiteral(which), span)];
            call_args.extend(args.iter().cloned());
            Some(ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(resolved_name("DateTime".to_string())),
                method: php_symbol_key("__elephc_date_sunfunc"),
                args: call_args,
            })
        }
        "gettimeofday" if args.len() <= 1 => {
            Some(static_call("DateTime", "__elephc_gettimeofday"))
        }
        "date_get_last_errors" if args.is_empty() => {
            Some(static_call("DateTime", "getLastErrors"))
        }
        // strftime($fmt[, $ts]) / gmstrftime(...) -> DateTime::__elephc_strftime($fmt, $ts|time(), utc).
        // The timestamp defaults to time() and the local/UTC flag is appended, so the synthetic
        // method receives a fixed 3-argument shape.
        "strftime" | "gmstrftime" if args.len() == 1 || args.len() == 2 => {
            let utc = bare == "gmstrftime";
            let span = args[0].span;
            let ts_arg = if args.len() == 2 {
                args[1].clone()
            } else {
                Expr::new(
                    ExprKind::FunctionCall {
                        name: resolved_name("time".to_string()),
                        args: vec![],
                    },
                    span,
                )
            };
            Some(ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(resolved_name("DateTime".to_string())),
                method: php_symbol_key("__elephc_strftime"),
                args: vec![
                    args[0].clone(),
                    ts_arg,
                    Expr::new(ExprKind::BoolLiteral(utc), span),
                ],
            })
        }
        "timezone_open" if args.len() == 1 => Some(new_object("DateTimeZone")),
        // timezone_identifiers_list([$group[, $country]]) and the equivalent static
        // DateTimeZone::listIdentifiers (rewritten below) both desugar to the
        // injected free function __elephc_list_identifiers, which filters a baked
        // group/country table. A free function is used (not the synthetic method) so
        // its built array<string> return keeps its element type and in_array works.
        "timezone_identifiers_list" if args.len() <= 2 => Some(ExprKind::FunctionCall {
            name: resolved_name("__elephc_list_identifiers".to_string()),
            args: args.to_vec(),
        }),
        // Reports the IANA release the bundled timezone-introspection data was
        // baked from. The value is read at Rust compile time from the same
        // version.data that crates/elephc-tz/data/generate.php writes alongside
        // the transitions/location/abbreviations tables, so it stays in lockstep
        // with the data the compiler embeds instead of a hand-maintained literal.
        "timezone_version_get" if args.is_empty() => {
            Some(ExprKind::StringLiteral(
                include_str!("../../crates/elephc-tz/data/version.data").trim().to_string(),
            ))
        }
        "date_interval_create_from_date_string" if args.len() == 1 => {
            Some(static_call("DateInterval", "createFromDateString"))
        }
        "date_diff" if args.len() == 2 => Some(method(0, "diff", &[1])),
        "date_diff" if args.len() == 3 => Some(method(0, "diff", &[1, 2])),
        "date_format" if args.len() == 2 => Some(method(0, "format", &[1])),
        "date_add" if args.len() == 2 => Some(method(0, "add", &[1])),
        "date_sub" if args.len() == 2 => Some(method(0, "sub", &[1])),
        "date_modify" if args.len() == 2 => Some(method(0, "modify", &[1])),
        "date_timestamp_get" if args.len() == 1 => Some(method(0, "getTimestamp", &[])),
        "date_timestamp_set" if args.len() == 2 => Some(method(0, "setTimestamp", &[1])),
        "date_timezone_get" if args.len() == 1 => Some(method(0, "getTimezone", &[])),
        "date_timezone_set" if args.len() == 2 => Some(method(0, "setTimezone", &[1])),
        "date_offset_get" if args.len() == 1 => Some(method(0, "getOffset", &[])),
        "date_date_set" if args.len() == 4 => Some(method(0, "setDate", &[1, 2, 3])),
        "date_isodate_set" if args.len() == 4 => Some(method(0, "setISODate", &[1, 2, 3])),
        "date_isodate_set" if args.len() == 3 => Some(method(0, "setISODate", &[1, 2])),
        "date_time_set" if args.len() == 3 => Some(method(0, "setTime", &[1, 2])),
        "date_time_set" if args.len() == 4 => Some(method(0, "setTime", &[1, 2, 3])),
        "date_time_set" if args.len() == 5 => Some(method(0, "setTime", &[1, 2, 3, 4])),
        "date_interval_format" if args.len() == 2 => Some(method(0, "format", &[1])),
        "timezone_name_get" if args.len() == 1 => Some(method(0, "getName", &[])),
        "timezone_offset_get" if args.len() == 2 => Some(method(0, "getOffset", &[1])),
        _ => None,
    }
}

/// PHP's plain function aliases, as `(alias, canonical)`: the alias behaves exactly like the
/// function it names, so a call is rewritten to that function and introspection answers for it.
///
/// Only aliases whose target elephc implements are listed; a call to any of them used to fail at
/// run time (`Call to undefined function sizeof()`) and `function_exists()` answered `false`.
pub(crate) const FUNCTION_ALIASES: &[(&str, &str)] = &[
    ("sizeof", "count"),
    ("key_exists", "array_key_exists"),
    ("pos", "current"),
    ("strchr", "strstr"),
    ("fputs", "fwrite"),
    ("doubleval", "floatval"),
    ("ini_alter", "ini_set"),
    ("user_error", "trigger_error"),
    ("diskfreespace", "disk_free_space"),
    ("set_file_buffer", "stream_set_write_buffer"),
    ("stream_register_wrapper", "stream_wrapper_register"),
    ("socket_set_blocking", "stream_set_blocking"),
];

/// Returns the function a PHP function alias names, matching the last namespace segment
/// case-insensitively like the date aliases.
pub(crate) fn canonical_function_alias(name: &str) -> Option<&'static str> {
    let bare = name.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
    FUNCTION_ALIASES
        .iter()
        .find(|(alias, _)| *alias == bare)
        .map(|(_, canonical)| *canonical)
}

/// Passes the variables behind `&$x` elements of a literal `call_user_func_array()` argument array
/// straight to the callback.
///
/// php binds a by-reference parameter to the referenced variable, so the callee's write reaches
/// it; a by-value parameter receives its value either way. The static desugaring of the call
/// turns the elements into arguments, where an array-reference node is not an expression at all:
/// the named form panicked the lowering and the positional form was refused ("callback parameter
/// $v must be passed a variable").
fn unwrap_call_user_func_array_references(
    function_name: &crate::names::Name,
    args: &[Expr],
    symbols: &Symbols,
) -> Option<ExprKind> {
    if !function_name
        .as_canonical()
        .trim_start_matches('\\')
        .eq_ignore_ascii_case("call_user_func_array")
    {
        return None;
    }
    let [callback, array] = args else {
        return None;
    };
    let unwrap = |expr: &Expr| match &expr.kind {
        ExprKind::ArrayReference(inner) | ExprKind::Reference(inner) => (**inner).clone(),
        _ => expr.clone(),
    };
    let has_reference =
        |expr: &Expr| matches!(expr.kind, ExprKind::ArrayReference(_) | ExprKind::Reference(_));
    // A callback held in a variable becomes the direct call `$cb(...)`, the path that writes a
    // by-reference parameter back to its variable; the static `call_user_func_array` desugaring
    // could not write a by-reference `mixed` parameter back into a typed local at all.
    // A callback named by a string literal that is a declared function or a builtin with a
    // by-reference parameter (`'sort'`, `'parse_str'`, `'preg_match'`) is the direct call too:
    // the static desugaring refused `call_user_func_array('sort', [&$a])` with "could not be
    // passed by reference" where php sorts `$a`.
    let named_callee = match &callback.kind {
        ExprKind::StringLiteral(raw) => {
            let name = raw.trim_start_matches('\\');
            let by_ref_builtin = crate::builtins::registry::function_sig(name)
                .is_some_and(|sig| sig.ref_params.iter().any(|by_ref| *by_ref));
            (!name.is_empty()
                && !name.contains("::")
                && (symbols.declares_function(name) || by_ref_builtin))
                .then(|| name.to_string())
        }
        _ => None,
    };
    if matches!(callback.kind, ExprKind::Variable(_)) || named_callee.is_some() {
        let call_args = match &array.kind {
            ExprKind::ArrayLiteral(items) if items.iter().any(has_reference) => {
                Some(items.iter().map(unwrap).collect::<Vec<_>>())
            }
            ExprKind::ArrayLiteralAssoc(pairs)
                if pairs.iter().any(|(_, value)| has_reference(value)) =>
            {
                pairs
                    .iter()
                    .map(|(key, value)| match &key.kind {
                        ExprKind::StringLiteral(name) => Some(Expr::new(
                            ExprKind::NamedArg {
                                name: name.clone(),
                                value: Box::new(unwrap(value)),
                            },
                            value.span,
                        )),
                        ExprKind::IntLiteral(_) => Some(unwrap(value)),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()
            }
            _ => None,
        };
        if let Some(args) = call_args {
            if let ExprKind::Variable(callback_var) = &callback.kind {
                return Some(ExprKind::ClosureCall {
                    var: callback_var.clone(),
                    args,
                });
            }
            if let Some(name) = named_callee {
                return Some(ExprKind::FunctionCall {
                    name: crate::names::Name::unqualified(&name),
                    args,
                });
            }
        }
    }
    let array_kind = match &array.kind {
        ExprKind::ArrayLiteral(items) if items.iter().any(has_reference) => {
            ExprKind::ArrayLiteral(items.iter().map(unwrap).collect())
        }
        ExprKind::ArrayLiteralAssoc(pairs) if pairs.iter().any(|(_, value)| has_reference(value)) => {
            ExprKind::ArrayLiteralAssoc(
                pairs
                    .iter()
                    .map(|(key, value)| (key.clone(), unwrap(value)))
                    .collect(),
            )
        }
        _ => return None,
    };
    Some(ExprKind::FunctionCall {
        name: function_name.clone(),
        args: vec![callback.clone(), Expr::new(array_kind, array.span)],
    })
}

/// Rewrites a call to a PHP function alias into a call to the function it names.
///
/// Like `compact`, only an unqualified or fully qualified spelling qualifies: an unqualified call
/// inside a namespace falls back to the global function at run time, and the caller has already
/// ruled out a user function of the same name.
fn rewrite_function_alias(
    name: &crate::names::Name,
    args: &[Expr],
    symbols: &Symbols,
) -> Option<ExprKind> {
    if !(name.is_unqualified() || name.is_fully_qualified()) {
        return None;
    }
    let alias = name.last_segment()?;
    let canonical = canonical_function_alias(alias)?;
    if symbols.declares_function(alias) {
        return None;
    }
    Some(ExprKind::FunctionCall {
        name: crate::names::Name::unqualified(canonical),
        args: args.to_vec(),
    })
}

/// The lowercase names of PHP's procedural date/time aliases, in one enumerable place.
///
/// Mirrors the name set in `rewrite_date_procedural_alias` (the alias arms there minus their
/// arity guards). This is the single source of truth behind both
/// [`is_date_procedural_alias`] (the predicate) and [`date_procedural_alias_names`] (the
/// enumeration): the dynamic `function_exists($name)` lowering bakes the enumeration into the
/// binary while the literal `function_exists('name')` fold calls the predicate, so keeping one
/// list makes it structurally impossible for the two paths to disagree about these names.
pub(crate) const DATE_PROCEDURAL_ALIASES: &[&str] = &[
    "idate",
    "mktime",
    "gmmktime",
    "date_create",
    "date_create_immutable",
    "date_create_from_format",
    "date_create_immutable_from_format",
    "date_parse_from_format",
    "date_parse",
    "date_sun_info",
    "date_sunrise",
    "date_sunset",
    "strptime",
    "timezone_name_from_abbr",
    "cal_to_jd",
    "cal_from_jd",
    "cal_days_in_month",
    "cal_info",
    "gregoriantojd",
    "jdtogregorian",
    "juliantojd",
    "jdtojulian",
    "frenchtojd",
    "jdtofrench",
    "jewishtojd",
    "jdtojewish",
    "jddayofweek",
    "jdmonthname",
    "jdtounix",
    "unixtojd",
    "easter_days",
    "easter_date",
    "gettimeofday",
    "date_get_last_errors",
    "strftime",
    "gmstrftime",
    "timezone_open",
    "timezone_identifiers_list",
    "timezone_location_get",
    "timezone_transitions_get",
    "timezone_abbreviations_list",
    "timezone_version_get",
    "date_interval_create_from_date_string",
    "date_diff",
    "date_format",
    "date_add",
    "date_sub",
    "date_modify",
    "date_timestamp_get",
    "date_timestamp_set",
    "date_timezone_get",
    "date_timezone_set",
    "date_offset_get",
    "date_date_set",
    "date_isodate_set",
    "date_time_set",
    "date_interval_format",
    "timezone_name_get",
    "timezone_offset_get",
];

/// Reports whether `name` matches one of PHP's procedural date/time aliases, regardless of arity.
///
/// Consults [`DATE_PROCEDURAL_ALIASES`] so `function_exists()` and other introspection builtins
/// recognize the same procedural surface that the resolver rewrites. Comparison is
/// case-insensitive on the last namespace segment, matching the resolver's behavior.
pub(crate) fn is_date_procedural_alias(name: &str) -> bool {
    let bare = name
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    DATE_PROCEDURAL_ALIASES.contains(&bare.as_str())
}

/// Returns the inclusive `(min, max)` argument-count range that
/// `rewrite_date_procedural_alias` accepts for a desugared procedural date/time alias, or
/// `None` when `name` is not such an alias.
///
/// This MUST stay in lockstep with the arity guards in `rewrite_date_procedural_alias`: it lets
/// the type checker turn a wrong-arity alias call (which fails to desugar and would otherwise be
/// reported as "Undefined function") into a precise arity diagnostic, matching how real builtins
/// like `checkdate()` are diagnosed. The `timezone_location_get`/`timezone_transitions_get`/
/// `timezone_abbreviations_list` introspection names are intentionally excluded: they are real
/// injected prelude functions (not rewrite arms), so their arity is validated normally.
pub(crate) fn date_procedural_alias_arity(name: &str) -> Option<(usize, usize)> {
    let bare = name
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let range = match bare.as_str() {
        "date_get_last_errors" | "timezone_version_get" => (0, 0),
        "mktime" | "gmmktime" => (0, 6),
        "date_create" | "date_create_immutable" => (0, 2),
        "cal_info" | "unixtojd" | "gettimeofday" => (0, 1),
        "easter_days" | "easter_date" | "timezone_identifiers_list" => (0, 2),
        "date_parse" | "jdtogregorian" | "jdtojulian" | "jdtofrench" | "jdtounix"
        | "timezone_open" | "date_interval_create_from_date_string" | "date_timestamp_get"
        | "date_timezone_get" | "date_offset_get" | "timezone_name_get" => (1, 1),
        "idate" | "jddayofweek" | "strftime" | "gmstrftime" => (1, 2),
        "timezone_name_from_abbr" | "jdtojewish" => (1, 3),
        "date_sunrise" | "date_sunset" => (1, 6),
        "date_diff" => (2, 3),
        "date_parse_from_format" | "cal_from_jd" | "jdmonthname" | "strptime"
        | "date_format" | "date_add" | "date_sub" | "date_modify" | "date_timestamp_set"
        | "date_timezone_set" | "date_interval_format" | "timezone_offset_get" => (2, 2),
        "date_create_from_format" | "date_create_immutable_from_format" => (2, 3),
        "date_sun_info" | "cal_days_in_month" | "gregoriantojd" | "juliantojd" | "frenchtojd"
        | "jewishtojd" => (3, 3),
        "date_isodate_set" => (3, 4),
        "date_time_set" => (3, 5),
        "cal_to_jd" | "date_date_set" => (4, 4),
        _ => return None,
    };
    Some(range)
}

/// Rewrites `Closure::fromCallable(<literal>)` to the first-class callable php builds from it.
///
/// `'name'` becomes `name(...)`, `'Class::m'` and `['Class', 'm']` become `Class::m(...)`,
/// `[$object, 'm']` becomes `$object->m(...)`, and a closure or first-class callable is returned
/// as itself (php hands back the same Closure). Anything else stays a runtime call. Only the
/// function name went through this before; the rest reached the eval bridge, which leaked its
/// argument and could not accept a compiled Closure at all ("function "" not found").
/// `arg` is already name-resolved. Callback strings name classes from the root namespace, and
/// `self`/`parent`/`static` inside one depend on the calling scope, so those stay runtime.
fn closure_from_literal_callable(
    arg: &Expr,
    current_namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Option<ExprKind> {
    let static_target = |class: &str, method: &str| -> Option<ExprKind> {
        let class = class.trim_start_matches('\\');
        if class.is_empty()
            || method.is_empty()
            || matches!(class.to_ascii_lowercase().as_str(), "self" | "parent" | "static")
        {
            return None;
        }
        Some(ExprKind::FirstClassCallable(CallableTarget::StaticMethod {
            receiver: StaticReceiver::Named(resolved_name(class.to_string())),
            method: php_symbol_key(method),
        }))
    };
    match &arg.kind {
        ExprKind::StringLiteral(candidate) => match candidate.split_once("::") {
            // A literal `"Class::method"` names no function: it stays a factory call, which
            // resolves the method (and its visibility) like a runtime-selected string.
            Some(_) => None,
            None => Some(ExprKind::FirstClassCallable(CallableTarget::Function(resolved_name(
                resolve_function_name(
                    &parse_callback_name(candidate),
                    current_namespace,
                    imports,
                    symbols,
                ),
            )))),
        },
        ExprKind::ArrayLiteral(items) => match items.as_slice() {
            [receiver, method] => {
                let ExprKind::StringLiteral(method) = &method.kind else {
                    return None;
                };
                if method.contains("::") {
                    return None;
                }
                match &receiver.kind {
                    ExprKind::StringLiteral(class) => static_target(class, method),
                    // `$object->m(...)` of a method the class lacks is php's Error, where the factory
                    // raises a TypeError: a build without the interpreter keeps `[$object, 'm']` on the factory, whose
                    // lowering checks the method when the closure is created.
                    _ if crate::no_interpreter::is_enabled() => None,
                    _ => Some(ExprKind::FirstClassCallable(CallableTarget::Method {
                        object: Box::new(receiver.clone()),
                        method: php_symbol_key(method),
                    })),
                }
            }
            _ => None,
        },
        ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_) => Some(arg.kind.clone()),
        _ => None,
    }
}

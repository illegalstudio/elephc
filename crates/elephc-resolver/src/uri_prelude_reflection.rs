//! Reflection-signature patching for the URI prelude, kept at the root because it
//! mutates the checker's `CheckResult`.

use elephc_preludes::synthetic_class::*;
use elephc_chopper::syntax::names::php_symbol_key;
use elephc_chopper::syntax::parser::ast::TypeExpr;
use crate::generics::GenericCheckResult;

/// Restores php-src's reflected parameter types for methods whose internal contract stays
/// wider (`mixed`) so nullable and runtime-checked URI values remain callable.
///
/// The public methods keep the prelude's runtime guards and exact `TypeError` wording; this
/// only repairs `ReflectionParameter::getType()` and the callable-signature metadata.
pub fn apply_reflection_signatures<R: GenericCheckResult + ?Sized>(check: &mut R) {
    let rfc_class = t_class("\\Uri\\Rfc3986\\Uri");
    let whatwg_class = t_class("\\Uri\\WhatWg\\Url");
    patch_signature(
        check,
        "Uri\\Rfc3986\\Uri",
        "parse",
        true,
        1,
        t_nullable(rfc_class.clone()),
    );
    patch_signature(
        check,
        "Uri\\Rfc3986\\Uri",
        "__construct",
        false,
        1,
        t_nullable(rfc_class.clone()),
    );
    patch_signature(check, "Uri\\Rfc3986\\Uri", "equals", false, 0, rfc_class);
    patch_signature(
        check,
        "Uri\\WhatWg\\Url",
        "parse",
        true,
        1,
        t_nullable(whatwg_class.clone()),
    );
    patch_signature(
        check,
        "Uri\\WhatWg\\Url",
        "__construct",
        false,
        1,
        t_nullable(whatwg_class.clone()),
    );
    patch_signature(check, "Uri\\WhatWg\\Url", "equals", false, 0, whatwg_class);
}

/// Replaces one reflected parameter type on a static or instance method.
fn patch_signature<R: GenericCheckResult + ?Sized>(
    check: &mut R,
    class: &str,
    method: &str,
    is_static: bool,
    index: usize,
    ty: TypeExpr,
) {
    let Some(info) = check.class_info_mut(class) else {
        return;
    };
    let param_types = if is_static {
        info.static_method_param_types_mut(&php_symbol_key(method))
    } else {
        info.method_param_types_mut(&php_symbol_key(method))
    };
    let Some(param_types) = param_types else {
        return;
    };
    if let Some(slot) = param_types.get_mut(index) {
        *slot = Some(ty);
    }
}

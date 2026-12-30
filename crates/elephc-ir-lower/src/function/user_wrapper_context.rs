//! Purpose:
//! Builds the synthetic PHP functions the fopen runtime calls to assign a user stream
//! wrapper's engine-owned `$context` property before `stream_open()`.
//!
//! Called from:
//! - `crate::program` after class methods have been lowered.
//!
//! Key details:
//! - php-src's `user_stream_create_object()` adds the `context` property before invoking
//!   `stream_open`; a class `__set` therefore observes the write. The runtime cannot call a
//!   PHP method directly, but it can call one of these synthetic functions with the wrapper
//!   object in the integer argument register.
//! - One function is emitted per class whose public `__set` exists, so the call is direct and
//!   the receiver keeps its raw object ABI instead of a boxed `mixed` cell.
//! - The body runs in the internal source mode so it may reach a native `FFI\CData::__set`
//!   (the user-visible method-call refusal is for ordinary source only).

use super::*;
use elephc_chopper::syntax::parser::ast::Visibility;
use elephc_preludes::synthetic_class::*;

/// Emits one `__elephc_user_wrapper_context_<class_id>(object $wrapper): void` per class
/// that declares a public `__set`.
pub fn lower_user_wrapper_context_dispatch(module: &mut Module) {
    let mut classes: Vec<(String, u64)> = module
        .class_infos
        .iter()
        .filter(|(_, class_info)| class_declares_public_set_method(class_info))
        .map(|(name, class_info)| (name.clone(), class_info.class_id))
        .collect();
    classes.sort_by_key(|(_, class_id)| *class_id);
    for (class_name, class_id) in classes {
        let signature = FunctionSig {
            params: vec![("wrapper".into(), PhpType::Object(class_name.clone()))],
            param_type_exprs: vec![Some(t_class(&format!("\\{class_name}")))],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Void,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        let statements = vec![s_expr(e_method_call(
            e_var("wrapper"),
            "__set",
            vec![e_str("context"), e_null()],
        ))];
        let mut function = super::builtin_wrappers::lower_internal_callable_body(
            module,
            &format!("__elephc_user_wrapper_context_{class_id}"),
            &signature,
            statements,
        );
        function.flags.is_internal = true;
        function.flags.is_synthetic = true;
        module.add_function(function);
    }
}

/// Returns whether the class declares a public `__set`, the handler PHP invokes for the
/// engine's wrapper-context property write.
fn class_declares_public_set_method(class_info: &ClassInfo) -> bool {
    class_info
        .methods
        .contains_key(&elephc_chopper::syntax::names::php_symbol_key("__set"))
        && class_info
            .method_visibilities
            .get(&elephc_chopper::syntax::names::php_symbol_key("__set"))
            .is_some_and(|visibility| matches!(visibility, Visibility::Public))
}

//! Purpose:
//! Home of the PHP `http_build_query` builtin: its declaration, checker hook and semantic
//! metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `__rt_http_build_query` is php-src's `php_url_encode_hash_ex()`: it walks nested arrays
//!   and the properties an object exposes outside its class, and writes bracketed names.
//! - `$data` is declared `mixed`, as PHP accepts an array or an object. A value whose static
//!   type is neither is a compile error; a boxed one that holds neither raises PHP's
//!   `TypeError` at run time.
//! - A null `$arg_separator` selects the default separator while an empty string is a
//!   separator of its own, so the operand keeps its null until the backend tests it.

use crate::semantics::{BuiltinArgumentLowering, BuiltinSemantics};
use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "http_build_query",
    check: check,
    semantics: semantics(),
}

/// Requires `$data` to be an array, an object, or a boxed value that may hold one.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let data = cx.args.iter().enumerate().find_map(|(index, argument)| match &argument.kind {
        elephc_chopper::syntax::parser::ast::ExprKind::NamedArg { name, value }
            if elephc_chopper::syntax::names::php_symbol_key(name) == "data" =>
        {
            Some(value.as_ref())
        }
        elephc_chopper::syntax::parser::ast::ExprKind::NamedArg { .. } => None,
        _ if index == 0 => Some(argument),
        _ => None,
    });
    if let Some(data) = data {
        let ty = cx.checker.infer_type(data, cx.env)?;
        if !matches!(
            ty.codegen_repr(),
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
                | PhpType::Mixed
                | PhpType::Union(_)
        ) {
            return Err(CompileError::new(
                data.span,
                "http_build_query() argument #1 ($data) must be an array or an object",
            ));
        }
    }
    Ok(PhpType::Str)
}

/// The runtime call, with `$arg_separator` kept nullable.
const fn semantics() -> BuiltinSemantics {
    let mut semantics =
        crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::HttpBuildQuery);
    semantics.argument_lowering = BuiltinArgumentLowering::PreserveNullable;
    semantics
}

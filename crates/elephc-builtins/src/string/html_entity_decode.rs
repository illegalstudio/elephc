//! Purpose:
//! Home of the PHP `html_entity_decode` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The typed runtime target has a validated `Str -> Str` EIR signature.
//! - The current runtime decoder implements the default quote/doctype policy and the five
//!   entities it shares with `htmlspecialchars`; non-default flags or encodings are rejected
//!   here instead of silently decoding with the wrong policy.
//! - Concrete helper symbols and registers are selected only by the target backend.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::{BinOp, Expr, ExprKind};
use elephc_core::value_model::PhpType;

builtin! {
    contract: "html_entity_decode",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::HtmlEntityDecode,
    ),
}

/// Validates the flags/encoding operands the runtime decoder can honour.
///
/// PHP's default flags are `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401` (11). The runtime applies
/// the quote bits at run time, so `ENT_NOQUOTES` (0), `ENT_COMPAT` (2) and `ENT_QUOTES` (3) are
/// all accepted, and a dynamic flag expression reaches the helper unchanged. The five entities
/// this decoder implements are common to every doctype, but the HTML5/XML-only table is not
/// implemented yet, so a constant HTML5/XML/XHTML doctype is still refused instead of silently
/// leaving those entity names undecoded. A non-UTF-8 encoding remains refused for the same
/// fail-closed reason.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    if let Some(flags) = cx.args.get(1) {
        if let Some(value) = constant_flags(flags) {
            if value & DOCTYPE_MASK != 0 {
                return Err(CompileError::new(
                    flags.span,
                    "html_entity_decode() currently supports only the HTML 4.01 doctype flags \
                     (ENT_HTML401); HTML5/XML/XHTML entity tables are not implemented",
                ));
            }
        }
    }
    if let Some(encoding) = cx.args.get(2) {
        let accepted = match &encoding.kind {
            ExprKind::StringLiteral(value) => {
                value.eq_ignore_ascii_case("UTF-8")
                    || value.eq_ignore_ascii_case("UTF8")
                    || value.eq_ignore_ascii_case("CP65001")
            }
            ExprKind::Null => true,
            _ => false,
        };
        if !accepted {
            return Err(CompileError::new(
                encoding.span,
                "html_entity_decode() currently supports only the UTF-8 encoding",
            ));
        }
    }
    Ok(PhpType::Str)
}

/// The doctype bits PHP uses to select the HTML5/XML/XHTML entity tables.
const DOCTYPE_MASK: i64 = 48;

/// Resolves a constant `ENT_*` flag expression to its bitmask.
///
/// The checker runs before constant folding, so `ENT_QUOTES | ENT_SUBSTITUTE` is still a
/// binary expression. `None` means the expression is not a constant (a dynamic flag operand,
/// which the runtime helper also accepts); the doctype bits are validated by [`check`].
fn constant_flags(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::ConstRef(name) => match name.as_str().trim_start_matches('\\') {
            "ENT_QUOTES" => Some(3),
            "ENT_HTML401" => Some(0),
            "ENT_NOQUOTES" => Some(0),
            "ENT_COMPAT" => Some(2),
            "ENT_IGNORE" => Some(4),
            "ENT_SUBSTITUTE" => Some(8),
            "ENT_XML1" => Some(16),
            "ENT_XHTML" => Some(32),
            "ENT_HTML5" => Some(48),
            "ENT_DISALLOWED" => Some(128),
            _ => None,
        },
        ExprKind::BinaryOp {
            left,
            op: BinOp::BitOr,
            right,
        } => Some(constant_flags(left)? | constant_flags(right)?),
        _ => None,
    }
}

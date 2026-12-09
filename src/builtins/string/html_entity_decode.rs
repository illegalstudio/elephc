//! Purpose:
//! Home of the PHP `html_entity_decode` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The typed runtime target has a validated `Str -> Str` EIR signature.
//! - The runtime decoder owns the quote policy and the named-entity tables; this home only
//!   rejects an encoding the helper cannot honour, instead of decoding with the wrong policy.
//! - Concrete helper symbols and registers are selected only by the target backend.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "html_entity_decode",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::HtmlEntityDecode,
    ),
}

/// Validates the flags/encoding operands the runtime decoder can honour.
///
/// PHP's default flags are `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401` (11). The runtime applies
/// the quote bits and the doctype table at run time, so every doctype (`ENT_HTML401`,
/// `ENT_HTML5`, `ENT_XHTML`, `ENT_XML1`) is accepted, and a dynamic flag expression reaches the
/// helper unchanged. UTF-8 and the Latin-1 spellings the prelude renders byte-for-byte are
/// accepted; any other encoding stays refused fail-closed.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    if let Some(encoding) = cx.args.get(2) {
        let accepted = match &encoding.kind {
            ExprKind::StringLiteral(value) => {
                let value = value.to_ascii_lowercase();
                matches!(
                    value.as_str(),
                    // UTF-8 spellings.
                    "utf-8" | "utf8" | "cp65001"
                        // The prelude renders these as one byte per code point.
                        | "iso-8859-1" | "iso8859-1" | "latin1"
                )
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

//! PHP `strpbrk`: return the suffix starting at the first byte in a character set.
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "strpbrk",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Strpbrk),
}

fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}

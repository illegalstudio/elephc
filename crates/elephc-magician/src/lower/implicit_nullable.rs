//! Purpose:
//! Gives a parameter of eval code the nullable type php gives `T $p = null`, and records the
//! compile-time deprecation php 8.4 raises for the implicit form.
//!
//! Called from:
//! - `signatures::lower_signature` for every function, method and closure signature.
//! - `parser::state::finish_program`, which attaches the recorded notes to the parsed program.
//!
//! Key details:
//! - A compiled file gets both from the per-file scope pass; eval code is parsed at run time,
//!   past that pass, so the same rule is applied while its signatures are lowered. By-reference
//!   parameters widen too (`int &$x = null` is `?int &$x`); only the compiled `#[Export]`
//!   contract keeps the written type, and eval code has no such declaration.
//! - The notes live in the immutable parsed program, so a cached parse reports them on every
//!   evaluation, as php compiles (and reports) the fragment each time.

use std::cell::RefCell;

use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, TypeExpr};

thread_local! {
    /// Notes recorded while one fragment is lowered, drained when its program is finished.
    static NOTES: RefCell<Vec<ImplicitNullableNote>> = const { RefCell::new(Vec::new()) };
    /// Qualified name of the class-like declaration whose members are being lowered.
    static CLASS: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The declaration a signature belongs to, as php-src names it in the deprecation.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImplicitNullableOwner {
    /// `f`, namespace-qualified.
    Function(String),
    /// `C::m`.
    Method(String),
    /// `{closure:FILE:LINE}`, named at report time because the file is the eval site's.
    Closure(i64),
}

/// One `T $p = null` parameter the lowering widened.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImplicitNullableNote {
    owner: ImplicitNullableOwner,
    parameter: String,
    line: i64,
}

impl ImplicitNullableNote {
    /// The php-src message, naming a closure through `file` (the eval site's file label).
    pub fn message(&self, file: &str) -> String {
        let owner = match &self.owner {
            ImplicitNullableOwner::Function(name) | ImplicitNullableOwner::Method(name) => name.clone(),
            ImplicitNullableOwner::Closure(line) => format!("{{closure:{file}:{line}}}"),
        };
        format!(
            "{owner}(): Implicitly marking parameter ${} as nullable is deprecated, the explicit \
             nullable type must be used instead",
            self.parameter
        )
    }

    /// The line of the parameter's default inside the fragment.
    pub fn line(&self) -> i64 {
        self.line
    }
}

/// Forgets the notes of an earlier lowering on this thread.
pub(crate) fn reset() {
    NOTES.with(|notes| notes.borrow_mut().clear());
    CLASS.with(|class| *class.borrow_mut() = None);
}

/// Takes the notes recorded since the last [`reset`].
pub(crate) fn take_notes() -> Vec<ImplicitNullableNote> {
    NOTES.with(|notes| std::mem::take(&mut *notes.borrow_mut()))
}

/// Runs `lower` with `class` named as the owner of the methods it lowers.
pub(super) fn with_class<R>(class: String, lower: impl FnOnce() -> R) -> R {
    let previous = CLASS.with(|current| current.borrow_mut().replace(class));
    let result = lower();
    CLASS.with(|current| *current.borrow_mut() = previous);
    result
}

/// Which declaration a signature being lowered belongs to.
pub(super) enum SignatureOwner<'a> {
    Function(&'a str),
    Method(&'a str),
    Closure(i64),
}

/// Widens `ty` when `default` is a literal `null` and the type rejects null, recording the note.
pub(super) fn widen(
    owner: &SignatureOwner<'_>,
    parameter: &str,
    ty: Option<TypeExpr>,
    default: Option<&Expr>,
) -> Option<TypeExpr> {
    let Some(default) = default.filter(|default| matches!(default.kind, ExprKind::Null)) else {
        return ty;
    };
    let ty = ty?;
    let Some(widened) = ty.implicitly_nullable() else {
        return Some(ty);
    };
    // A runtime fragment spells a union's null member by name, as the parser does for a
    // written `A|B|null`; the shared widening appends the compiled spelling (`Void`).
    let widened = match widened {
        TypeExpr::Union(mut members) => {
            if let Some(last) = members.last_mut().filter(|last| matches!(last, TypeExpr::Void)) {
                *last = TypeExpr::Named(elephc_chopper::syntax::names::Name::unqualified("null"));
            }
            TypeExpr::Union(members)
        }
        other => other,
    };
    let owner = match owner {
        SignatureOwner::Function(name) => ImplicitNullableOwner::Function((*name).to_owned()),
        SignatureOwner::Method(name) => {
            let class = CLASS.with(|class| class.borrow().clone()).unwrap_or_default();
            ImplicitNullableOwner::Method(format!("{class}::{name}"))
        }
        SignatureOwner::Closure(line) => ImplicitNullableOwner::Closure(*line),
    };
    NOTES.with(|notes| {
        notes.borrow_mut().push(ImplicitNullableNote {
            owner,
            parameter: parameter.to_owned(),
            line: i64::from(default.span.line),
        });
    });
    Some(widened)
}

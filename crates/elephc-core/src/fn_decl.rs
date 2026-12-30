//! Function declaration record (moved from the root checker in split step 68).

use elephc_chopper::syntax::parser::ast::{Expr, TypeExpr};


/// FnDecl stores a user-defined function's declaration metadata: parameter names,
/// types, defaults, variadic marker, return type, span, body statements, and
/// attributes (currently only `#[\Deprecated]` is consulted).
#[derive(Clone)]
pub struct FnDecl {
    /// Declared type parameters (`function f<T>(...)`), empty for an ordinary function.
    ///
    /// A non-empty list makes this declaration a TEMPLATE: it is deliberately absent from
    /// `Checker::functions`, because its parameter types mention names that have no
    /// representation until a call site supplies type arguments. Each call site instantiates
    /// it under a synthetic monomorphic name instead.
    pub type_params: Vec<elephc_chopper::syntax::parser::ast::TypeParam>,
    pub params: Vec<String>,
    pub param_types: Vec<Option<TypeExpr>>,
    /// Attribute groups aligned with the declared parameters plus the variadic parameter, if any.
    pub param_attributes: Vec<Vec<elephc_chopper::syntax::parser::ast::AttributeGroup>>,
    pub defaults: Vec<Option<Expr>>,
    pub ref_params: Vec<bool>,
    pub variadic: Option<String>,
    /// Whether the variadic parameter was declared by reference (`&...$args`).
    pub variadic_by_ref: bool,
    /// Declared element type hint on the variadic parameter (`int ...$xs`), if any.
    pub variadic_type: Option<TypeExpr>,
    pub return_type: Option<TypeExpr>,
    /// `true` when declared with `function &f()` — the function returns a reference.
    pub by_ref_return: bool,
    pub span: elephc_chopper::syntax::span::Span,
    pub body: Vec<elephc_chopper::syntax::parser::ast::Stmt>,
    /// Attribute groups attached to the original `function` declaration.
    /// Currently consulted only for `#[\Deprecated]` detection.
    pub attributes: Vec<elephc_chopper::syntax::parser::ast::AttributeGroup>,
    /// Whether this declaration came from compiler-injected `SourceMode::Internal` code.
    ///
    /// Such functions model PHP internals, so a matching `PreludeProvided` contract keeps the
    /// internal maximum arity instead of PHP's user-function surplus-argument tolerance.
    pub internal_prelude: bool,
}

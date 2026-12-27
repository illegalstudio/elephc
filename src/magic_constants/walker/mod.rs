//! Purpose:
//! Defines the reusable AST walker contract for magic-constant substitution passes.
//! Provides pass hooks for magic constants and scope entry/exit events.
//!
//! Called from:
//! - `crate::magic_constants::file_pass`, `scope_pass`, and `trait_binding`.
//!
//! Key details:
//! - Walkers rebuild AST nodes while preserving spans and delegating context-specific substitutions to `Pass`.

mod call_types;
mod exprs;
mod members;
mod stmts;

use crate::names::Name;
use crate::parser::ast::{ExprKind, MagicConstant};
use crate::span::Span;

pub(super) use members::{walk_class_constant, walk_class_method, walk_class_property};
pub(crate) use stmts::walk_program;

/// Walks one expression outside a statement, such as a parameter default.
pub(crate) fn walk_expression<P: Pass>(expr: crate::parser::ast::Expr, pass: &mut P) -> crate::parser::ast::Expr {
    exprs::walk_expr(expr, pass)
}

use crate::parser::ast::TypeExpr;

/// Walks one function, method or closure parameter: its declared type and its default.
///
/// `exported` is true for the parameters of an `#[Export]` function declaration.
pub(super) fn walk_param<P: Pass>(
    (name, ty, default, by_ref): (String, Option<TypeExpr>, Option<crate::parser::ast::Expr>, bool),
    pass: &mut P,
    span: Span,
    exported: bool,
) -> (String, Option<TypeExpr>, Option<crate::parser::ast::Expr>, bool) {
    let ty = ty.map(|ty| {
        let ty = pass.transform_param_type(&name, ty, default.as_ref(), by_ref, exported, span);
        pass.transform_value_type(ty, span)
    });
    let default = default.map(|default| {
        pass.enter_param_default(ty.as_ref());
        let walked = exprs::walk_expr(default, pass);
        pass.leave_param_default();
        walked
    });
    (name, ty, default, by_ref)
}

/// Routes one inheritance clause entry (`extends Box<int>`, `implements Repository<User>`)
/// through [`Pass::transform_type`], and puts the answer back in the shape the AST stores it.
///
/// An inherited name is a type position like any other — it is the only place a generic class
/// is named without a `TypeExpr` around it — so a pass that rewrites `Box<int>` to the
/// instantiated class has to see it here too, or a class would end up extending the TEMPLATE.
///
/// A pass that turns the clause into something that is not a class type has said nothing usable
/// about inheritance, so the original is kept: `extends` needs a name, not an `int`.
pub(super) fn walk_inherited<P: Pass>(
    name: Name,
    args: Vec<TypeExpr>,
    pass: &P,
    span: Span,
) -> (Name, Vec<TypeExpr>) {
    let written = if args.is_empty() {
        TypeExpr::Named(name.clone())
    } else {
        TypeExpr::GenericClass {
            name: name.clone(),
            args: args.clone(),
        }
    };
    match pass.transform_type(written, span) {
        TypeExpr::Named(resolved) => (resolved, Vec::new()),
        TypeExpr::GenericClass {
            name: resolved,
            args,
        } => (resolved, args),
        _ => (name, args),
    }
}

/// Routes a static receiver through [`Pass::transform_type`], collapsing it once it is concrete.
///
/// A receiver that is no longer generic is an ordinary named receiver, and collapsing it HERE is
/// what keeps `StaticReceiver::Generic` out of every later pass — the instantiating pass only
/// has to answer "what does this type become", never "and which receiver should replace it".
///
/// A pass that turns the receiver into something that is not a class type has said nothing
/// usable about it, so the original is kept: `::` needs a class, not an `int`.
pub(super) fn walk_static_receiver<P: Pass>(
    receiver: crate::parser::ast::StaticReceiver,
    pass: &P,
    span: Span,
) -> crate::parser::ast::StaticReceiver {
    walk_static_receiver_with(receiver, pass, span, true)
}

/// [`walk_static_receiver`], where `mention` says the receiver is a real use of the class.
/// `Name::class` is not: php keeps the spelling written there, so it skips
/// [`Pass::rewrite_class_mention`].
pub(super) fn walk_static_receiver_with<P: Pass>(
    receiver: crate::parser::ast::StaticReceiver,
    pass: &P,
    span: Span,
    mention: bool,
) -> crate::parser::ast::StaticReceiver {
    use crate::parser::ast::StaticReceiver;
    let StaticReceiver::Generic(class_type) = receiver else {
        // A plain named receiver can still be renamed: `Box::of(5)` names a template until the
        // checker works out which instantiation it meant.
        if let StaticReceiver::Named(name) = receiver {
            let name = pass.transform_class_reference(name, span);
            return StaticReceiver::Named(if mention { pass.rewrite_class_mention(name) } else { name });
        }
        return receiver;
    };
    match pass.transform_type(class_type, span) {
        TypeExpr::Named(name) => StaticReceiver::Named(name),
        class_type => StaticReceiver::Generic(class_type),
    }
}

/// Routes a list of inherited names and their type arguments through [`walk_inherited`].
///
/// `args` is padded to the length of `names` first: the two are aligned index by index, and a
/// declaration parsed before this field existed — or built by a synthetic-class pass — carries
/// a shorter list than its `implements`.
pub(super) fn walk_inherited_list<P: Pass>(
    names: Vec<Name>,
    mut args: Vec<Vec<TypeExpr>>,
    pass: &P,
    span: Span,
) -> (Vec<Name>, Vec<Vec<TypeExpr>>) {
    args.resize(names.len(), Vec::new());
    let mut walked_names = Vec::with_capacity(names.len());
    let mut walked_args = Vec::with_capacity(names.len());
    for (name, name_args) in names.into_iter().zip(args) {
        let (name, name_args) = walk_inherited(name, name_args, pass, span);
        walked_names.push(name);
        walked_args.push(name_args);
    }
    (walked_names, walked_args)
}

/// Routes each trait a declaration uses (`use Holder<int>;`) through the pass, as an inherited
/// name: a used trait is a class-like mention without a `TypeExpr` around it, exactly like an
/// `implements` entry.
///
/// A trait the pass RENAMES is renamed in the adaptation block too. `Holder::get insteadof
/// Other` names the trait by its written spelling, and once `use Holder<int>` means the
/// instantiated trait, an adaptation still naming `Holder` would point at a trait the
/// declaration no longer uses. Only a spelling that stands for exactly one used trait is
/// renamed; two instantiations of one template leave `Holder::` as ambiguous as it was.
pub(super) fn walk_trait_uses<P: Pass>(
    trait_uses: Vec<crate::parser::ast::TraitUse>,
    pass: &P,
    span: Span,
) -> Vec<crate::parser::ast::TraitUse> {
    use crate::parser::ast::{TraitAdaptation, TraitUse};
    trait_uses
        .into_iter()
        .map(|trait_use| {
            let TraitUse {
                trait_names,
                type_args,
                adaptations,
                span: use_span,
            } = trait_use;
            let written = trait_names.clone();
            let (trait_names, type_args) = walk_inherited_list(trait_names, type_args, pass, span);
            let renamed = |name: Name| -> Name {
                let mut matches = written
                    .iter()
                    .zip(&trait_names)
                    .filter(|(before, _)| before.as_str().eq_ignore_ascii_case(name.as_str()));
                match (matches.next(), matches.next()) {
                    (Some((_, after)), None) => after.clone(),
                    _ => name,
                }
            };
            let adaptations = adaptations
                .into_iter()
                .map(|adaptation| match adaptation {
                    TraitAdaptation::Alias {
                        trait_name,
                        method,
                        alias,
                        visibility,
                        is_final,
                    } => TraitAdaptation::Alias {
                        trait_name: trait_name.map(&renamed),
                        method,
                        alias,
                        visibility,
                        is_final,
                    },
                    TraitAdaptation::InsteadOf {
                        trait_name,
                        method,
                        instead_of,
                    } => TraitAdaptation::InsteadOf {
                        trait_name: trait_name.map(&renamed),
                        method,
                        instead_of: instead_of.into_iter().map(&renamed).collect(),
                    },
                })
                .collect();
            TraitUse {
                trait_names,
                type_args,
                adaptations,
                span: use_span,
            }
        })
        .collect()
}

pub(crate) trait Pass {
    /// Transforms a rebuilt statement after its children have been visited.
    fn transform_stmt(&self, stmt: crate::parser::ast::Stmt) -> crate::parser::ast::Stmt {
        stmt
    }

    /// Transforms the walked statement list of one label and variable scope: a function,
    /// method or closure body. A braced `namespace` block is not one: it shares the scope of
    /// the list that holds it.
    ///
    /// Called after the body's own statements and nested scopes have been rebuilt, so a pass
    /// that restructures a whole body (`crate::goto_lowering`) sees inner scopes already
    /// processed and never has to find them inside expressions itself. The top-level program is
    /// not routed through here: its caller owns that list. Default returns it unchanged.
    fn transform_scope_body(
        &self,
        body: Vec<crate::parser::ast::Stmt>,
    ) -> Vec<crate::parser::ast::Stmt> {
        body
    }

    /// Transforms the span of a rebuilt expression. Default returns it unchanged; a pass that
    /// copies a body under a new source identity retags every expression here.
    fn transform_expr_span(&self, span: Span) -> Span {
        span
    }

    /// Transforms a rebuilt expression after its children have been visited. Default returns
    /// it unchanged; `crate::assertions` replaces `assert()` calls here.
    fn transform_expr(&self, expr: crate::parser::ast::Expr) -> crate::parser::ast::Expr {
        expr
    }

    /// Transforms a magic constant node (e.g., `__FILE__`, `__LINE__`) into its
    /// substituted expression. Called for every `MagicConstant` encountered during the walk.
    fn transform_magic(&self, span: Span, mc: MagicConstant) -> ExprKind;
    /// Rewrites a class named at a use site (`new X`, `X::m()`, `$o instanceof X`), but not in
    /// `X::class`. Default returns it unchanged; the class-alias pass maps an alias to its class.
    fn rewrite_class_mention(&self, name: Name) -> Name {
        name
    }
    /// Rewrites the arguments of a call to the function or constructor `callee` (lowercase,
    /// no leading backslash). Default returns them unchanged.
    fn transform_call_args(
        &self,
        _callee: &str,
        args: Vec<crate::parser::ast::Expr>,
    ) -> Vec<crate::parser::ast::Expr> {
        args
    }
    /// Transforms a string literal encountered in a position where a magic constant
    /// might appear (e.g., as the argument to `define`). Default returns the string unchanged.
    fn transform_string(&self, value: String) -> ExprKind {
        ExprKind::StringLiteral(value)
    }
    /// Transforms storage and identity types. The default value-annotation hook delegates here,
    /// so implementing only this method still reaches every `TypeExpr` position:
    /// typed locals, `buffer<T>` element types, class property, constant and method
    /// annotations, the inheritance clauses' type arguments, and the parameter, variadic and
    /// return types of functions, methods and closures. Default returns it unchanged.
    ///
    /// The walk is exhaustive (neither statement nor expression match carries a wildcard arm),
    /// which is what makes this hook a complete substitution point rather than a best effort.
    ///
    /// `span` is the nearest enclosing declaration's span — the statement, the member, or the
    /// expression. A `TypeExpr` carries none of its own, and a pass that REJECTS a type (an
    /// unknown generic class, an arity mismatch) has to report it somewhere the programmer can
    /// find; `Span::dummy()` would lose the file, because include resolution splices every file
    /// into one program and the span is all that recovers which one a diagnostic came from.
    fn transform_type(
        &self,
        ty: crate::parser::ast::TypeExpr,
        _span: Span,
    ) -> crate::parser::ast::TypeExpr {
        ty
    }

    /// Transforms a PHP value annotation, as distinct from a storage element or type argument.
    /// Generic substitution uses scalar carriers here while other passes retain their type hook.
    fn transform_value_type(&self, ty: TypeExpr, span: Span) -> TypeExpr {
        self.transform_type(ty, span)
    }

    /// Rewrites one parameter's declared type, given the parameter's name, default,
    /// by-reference flag and whether its function is `#[Export]`ed, before
    /// [`Pass::transform_value_type`] sees it. Called with the function, method or closure
    /// scope already entered. Default returns it unchanged.
    fn transform_param_type(
        &mut self,
        _name: &str,
        ty: TypeExpr,
        _default: Option<&crate::parser::ast::Expr>,
        _by_ref: bool,
        _exported: bool,
        _span: Span,
    ) -> TypeExpr {
        ty
    }

    /// Transforms a class NAMED at a use site — a construction or a static receiver.
    ///
    /// Exists for one caller: `generics::classes` renaming `new Box(5)` and `Box::of(5)` to the
    /// class the checker inferred for each. A `new` and a `::` cannot share a span, so both go
    /// through one hook and one map. The default makes every other pass ignore it entirely.
    fn transform_class_reference(&self, class_name: Name, _span: Span) -> Name {
        class_name
    }

    /// Transforms the class a `new` expression constructs.
    ///
    /// Delegates to [`Pass::transform_class_reference`] by default. `generics::classes`
    /// overrides it because a construction inside a parameter default can be resolved where a
    /// static receiver must not be: `Box::class` there still names the written class.
    fn transform_constructed_class(&self, class_name: Name, span: Span) -> Name {
        self.transform_class_reference(class_name, span)
    }

    /// Called before walking a parameter default, with the parameter's declared type as already
    /// transformed by [`Pass::transform_value_type`] (`None` for an untyped parameter).
    fn enter_param_default(&mut self, _declared: Option<&TypeExpr>) {}

    /// Called after walking a parameter default.
    fn leave_param_default(&mut self) {}

    /// Rebinds a function referenced by a direct call or a first-class callable.
    fn transform_function_reference(&self, name: Name) -> Name { name }

    /// Rebinds a named instanceof target independently of generic instantiation.
    fn transform_instanceof_reference(&self, name: Name) -> Name { name }

    /// Transforms the NAME of an instance method call.
    ///
    /// Exists for one caller: `generics::classes` renaming `$b->pickOr(1, 0)` to the
    /// instantiation the checker inferred for it, `pickOr<int>`. A generic method is a template
    /// and its instantiations are ordinary methods with distinct names, so the call has to name
    /// the one it selected — nothing downstream could work it out, because only the checker knows
    /// the argument types. The default makes every other pass ignore it entirely.
    fn transform_method_call_name(&self, method: String, _span: Span) -> String {
        method
    }

    /// Called for each `use` declaration, in source order, before the statements it governs.
    fn observe_use_decl(&mut self, _imports: &[crate::parser::ast::UseItem]) {}
    /// Returns whether a function declaration's attributes name the `#[Export]` attribute,
    /// passed to [`Pass::transform_param_type`]. The default reads the names as written.
    fn marks_export(&self, attributes: &[crate::parser::ast::AttributeGroup]) -> bool {
        crate::exports::attributes_mark_export(attributes)
    }
    /// Called when entering a `namespace` declaration (the `namespace Foo;` statement).
    fn enter_namespace_decl(&mut self, _name: &Option<Name>) {}
    /// Called when entering a namespace block scope.
    fn enter_namespace_block(&mut self, _name: &Option<Name>) {}
    /// Called when leaving a namespace block scope.
    fn leave_namespace_block(&mut self) {}
    /// Called when entering a top-level function definition.
    fn enter_function(&mut self, _name: &str) {}
    /// Called when leaving a top-level function definition.
    fn leave_function(&mut self) {}
    /// Called when entering a class or interface declaration.
    fn enter_class(&mut self, _name: &str) {}
    /// Called after [`Pass::enter_class`] for a class declaration, with its parent and
    /// interfaces as written, before the walker transforms them.
    fn observe_class_heritage(&mut self, _extends: Option<&Name>, _implements: &[Name]) {}
    /// Called when leaving a class or interface declaration.
    fn leave_class(&mut self) {}
    /// Called around the inheritance clauses (`extends`/`implements`) of the class or
    /// interface just entered, so a pass can tell an inherited name from a member type.
    fn enter_heritage(&mut self) {}
    /// Called after the inheritance clauses of the class or interface just entered.
    fn leave_heritage(&mut self) {}
    /// Called when entering a trait declaration.
    fn enter_trait(&mut self, _name: &str) {}
    /// Called when leaving a trait declaration.
    fn leave_trait(&mut self) {}
    /// Called when entering a method (class/trait/interface method).
    /// Called when entering a method, with the type parameters it declares of its own.
    ///
    /// The list is how a pass tells a generic METHOD from an ordinary one. `generics::classes`
    /// needs it: a `Box<U>` written inside `map<U>` names no class, and instantiating it would
    /// emit a class called `Box<U>` — the same trap a generic FUNCTION's body springs, which is
    /// why that one is guarded by an `in_template` counter too.
    fn enter_method(&mut self, _name: &str, _type_params: &[crate::parser::ast::TypeParam]) {}
    /// Called when leaving a method (class/trait/interface method).
    fn leave_method(&mut self) {}
    /// Called when entering a closure definition.
    fn enter_closure(&mut self, _span: Span) {}
    /// Called when leaving a closure definition.
    fn leave_closure(&mut self) {}
}

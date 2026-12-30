//! The pgsql legacy prelude's name-rewriting visitor, kept at the root because the
//! `Pass` trait lives in the root `magic_constants::walker` module.

use elephc_chopper::syntax::names::Name;
use elephc_chopper::syntax::parser::ast::{ExprKind, MagicConstant, Stmt, StmtKind, TypeExpr};
use elephc_chopper::syntax::span::Span;
use elephc_core::magic_constants::walker::Pass;
use crate::pgsql_prelude::legacy::{owner_name, private_function, public_name};

/// Rebinds calls inside the compiled extension so they operate on native owners.
pub struct NativeNames;
pub const OWNERS: &str = "__ElephcPg80";
impl Pass for NativeNames {
    fn transform_magic(&self, _: Span, value: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(value)
    }
    fn transform_function_reference(&self, name: Name) -> Name {
        if public_name(name.as_str()) {
            Name::unqualified(private_function(name.as_str()))
        } else {
            name
        }
    }
    fn transform_class_reference(&self, name: Name, _: Span) -> Name {
        owner_name(name)
    }
    fn transform_instanceof_reference(&self, name: Name) -> Name {
        owner_name(name)
    }
    fn transform_type(&self, ty: TypeExpr, span: Span) -> TypeExpr {
        match ty {
            TypeExpr::Named(name) => TypeExpr::Named(owner_name(name)),
            TypeExpr::Nullable(inner) => TypeExpr::Nullable(Box::new(self.transform_type(*inner, span))),
            TypeExpr::Union(types) => {
                TypeExpr::Union(types.into_iter().map(|t| self.transform_type(t, span)).collect())
            }
            ty => ty,
        }
    }
    fn transform_stmt(&self, mut stmt: Stmt) -> Stmt {
        match &mut stmt.kind {
            StmtKind::FunctionDecl { name, .. } if public_name(name) => *name = private_function(name),
            StmtKind::NamespaceBlock { name: Some(name), .. } if name.as_str().eq_ignore_ascii_case("PgSql") => {
                *name = Name::unqualified(OWNERS)
            }
            _ => {}
        }
        stmt
    }
}
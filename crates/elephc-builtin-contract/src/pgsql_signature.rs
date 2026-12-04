//! Purpose:
//! PHP profile changes to ext/pgsql declarations, measured from each minor's pgsql.stub.php.
//!
//! Called from:
//! - AOT and eval reflection for functions in the pgsql catalog.
//!
//! Key details:
//! - Version-dependent argument and return types follow the selected PHP minor.

use crate::{BuiltinContract, ParamSpec, TypeSpec};

/// The public signature for one selected PHP profile, independent of native bridge storage.
pub struct PgsqlSignature {
    pub name: &'static str,
    pub params: Vec<ParamSpec>,
    pub returns: TypeSpec,
    pub is_deprecated: bool,
}

impl PgsqlSignature {
    /// Optional slots include PHP's UNKNOWN defaults even though reflection cannot read their value.
    pub fn required_param_count(&self) -> usize {
        self.params.iter().take_while(|parameter| parameter.default.is_none()).count()
    }
}

/// Applies the differences from the canonical PHP 8.5 declaration for this minor.
pub fn pgsql_signature(contract: &BuiltinContract, version_id: u32) -> PgsqlSignature {
    let mut params = contract.params.to_vec();
    let mut returns = contract.returns;
    if version_id < 80_300 {
        match contract.name {
            "pg_trace" => params.truncate(3),
            "pg_close" | "pg_untrace" => returns = TypeSpec::Bool,
            _ => {}
        }
    }
    if version_id < 80_400 && contract.name == "pg_select" {
        params[2].default = None;
    }
    if version_id < 80_500 && contract.name == "pg_copy_from" {
        params[2].ty = TypeSpec::Array;
    }
    if version_id >= 80_600 && contract.name == "pg_close_stmt" {
        params[0].ty = TypeSpec::Class("PgSql\\Connection");
    }
    if version_id < 80_100 {
        // Resource hints cannot appear in PHP declarations. PHP 8.1 introduced
        // the three classes, allowing the previously untyped positions to acquire hints.
        for parameter in &mut params {
            if includes_pgsql_handle(parameter.ty) { parameter.ty = TypeSpec::Untyped; }
        }
        if includes_pgsql_handle(returns) { returns = TypeSpec::Untyped; }
    }
    let is_deprecated = contract.deprecation.is_some_and(|deprecation|
        deprecation.since.is_none_or(|since| since.version_id() <= version_id));
    PgsqlSignature { name: contract.name, params, returns, is_deprecated }
}

/// Recognizes PostgreSQL handle alternatives inside unions and nullable shorthand.
fn includes_pgsql_handle(ty: TypeSpec) -> bool {
    match ty {
        TypeSpec::Class(name) => name.starts_with("PgSql\\"),
        TypeSpec::Nullable(inner) => includes_pgsql_handle(*inner),
        TypeSpec::Union(types) => types.iter().copied().any(includes_pgsql_handle),
        _ => false,
    }
}

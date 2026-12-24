//! Purpose:
//! Decides `if` conditions that depend only on the compile's PHP profile, so the bodies that
//! profile can never run stop pulling their includes and declarations into the program.
//!
//! Called from:
//! - `crate::conditional::stmts::rewrite_stmt_kind()` for every `if` / `elseif` chain.
//!
//! Key details:
//! - `PHP_VERSION`, `PHP_VERSION_ID`, `PHP_MAJOR_VERSION`, `PHP_MINOR_VERSION`,
//!   `PHP_RELEASE_VERSION` and `phpversion()` are constants of a compiled binary: they report the
//!   `--php-version` profile, never the php that happens to run the compiler. A condition built
//!   only from them, literals, comparisons, `!`, `&&`, `||`, `str_starts_with()` and
//!   `version_compare()` therefore has one value for the whole life of the binary.
//! - Only the BODIES of the branches that cannot run are emptied. The conditions stay, so the
//!   binary still evaluates them exactly as php would (to the same answer), and the profile
//!   report still sees every profile-dependent construct.
//! - Libraries pick per-version files this way, e.g. thecodingmachine/safe's
//!   `if (str_starts_with(PHP_VERSION, "8.1.")) { require_once __DIR__ . '/8.1/zlib.php'; }`
//!   repeated for every supported minor version. Keeping all branches made the resolver load
//!   every version's file and report each function as declared twice.
//! - A condition that mentions no profile symbol is left alone: literal-only conditions keep
//!   their existing handling in the resolver.

use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt};
use crate::php_version::PhpVersion;

/// A value a profile condition can evaluate to.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Int(i64),
    Str(String),
    Bool(bool),
}

impl Value {
    /// php's truthiness of the value.
    fn truthy(&self) -> bool {
        match self {
            Value::Int(value) => *value != 0,
            Value::Str(value) => !(value.is_empty() || value == "0"),
            Value::Bool(value) => *value,
        }
    }
}

/// Empties the bodies of the branches of an `if` / `elseif` / `else` chain that the compile's
/// PHP profile can never run.
///
/// Walks the chain in php's evaluation order. A condition that folds to false empties its own
/// body; one that folds to true empties every later body, `else` included; one that does not
/// fold stops the walk, since everything after it depends on a runtime value.
pub(super) fn prune_profile_branches(
    condition: &Expr,
    then_body: &mut Vec<Stmt>,
    elseif_clauses: &mut [(Expr, Vec<Stmt>)],
    else_body: &mut Option<Vec<Stmt>>,
) {
    prune_with_profile(
        crate::codegen_support::compile_php_version(),
        condition,
        then_body,
        elseif_clauses,
        else_body,
    );
}

/// [`prune_profile_branches`] against an explicit profile.
fn prune_with_profile(
    profile: PhpVersion,
    condition: &Expr,
    then_body: &mut Vec<Stmt>,
    elseif_clauses: &mut [(Expr, Vec<Stmt>)],
    else_body: &mut Option<Vec<Stmt>>,
) {
    match fold_profile_condition(condition, profile) {
        Some(true) => {
            for (_, body) in elseif_clauses.iter_mut() {
                body.clear();
            }
            if let Some(body) = else_body.as_mut() {
                body.clear();
            }
            return;
        }
        Some(false) => then_body.clear(),
        None => return,
    }
    for index in 0..elseif_clauses.len() {
        match fold_profile_condition(&elseif_clauses[index].0, profile) {
            Some(true) => {
                for (_, body) in elseif_clauses[index + 1..].iter_mut() {
                    body.clear();
                }
                if let Some(body) = else_body.as_mut() {
                    body.clear();
                }
                return;
            }
            Some(false) => elseif_clauses[index].1.clear(),
            None => return,
        }
    }
}

/// Folds `condition` to a boolean when it depends only on the profile, `None` otherwise.
fn fold_profile_condition(condition: &Expr, profile: PhpVersion) -> Option<bool> {
    if !mentions_profile(condition) {
        return None;
    }
    eval(condition, profile).map(|value| value.truthy())
}

/// Whether the expression reads a profile constant or calls `phpversion()`.
fn mentions_profile(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ConstRef(name) => profile_constant_name(name).is_some(),
        ExprKind::FunctionCall { name, args } => {
            global_function_name(name).as_deref() == Some("phpversion")
                || args.iter().any(mentions_profile)
        }
        ExprKind::BinaryOp { left, right, .. } => mentions_profile(left) || mentions_profile(right),
        ExprKind::Not(inner) => mentions_profile(inner),
        _ => false,
    }
}

/// The profile constant a name refers to, if any.
///
/// php resolves an unqualified constant in a namespace to the global one when the namespace
/// declares none; no namespace can declare a constant named after a core one in practice, and
/// the qualified forms (`Foo\PHP_VERSION`) are excluded outright.
fn profile_constant_name(name: &crate::names::Name) -> Option<&'static str> {
    if name.parts.len() != 1 || matches!(name.kind, crate::names::NameKind::Qualified) {
        return None;
    }
    match name.parts[0].as_str() {
        "PHP_VERSION" => Some("PHP_VERSION"),
        "PHP_VERSION_ID" => Some("PHP_VERSION_ID"),
        "PHP_MAJOR_VERSION" => Some("PHP_MAJOR_VERSION"),
        "PHP_MINOR_VERSION" => Some("PHP_MINOR_VERSION"),
        "PHP_RELEASE_VERSION" => Some("PHP_RELEASE_VERSION"),
        _ => None,
    }
}

/// The lowercase global function a call name refers to, when it is a single segment.
///
/// An unqualified call inside a namespace falls back to the global function only when the
/// namespace declares none; the functions folded here are core functions no library redeclares.
fn global_function_name(name: &crate::names::Name) -> Option<String> {
    if name.parts.len() != 1 || matches!(name.kind, crate::names::NameKind::Qualified) {
        return None;
    }
    Some(name.parts[0].to_ascii_lowercase())
}

/// Evaluates a profile-only expression; `None` for anything outside the supported subset.
fn eval(expr: &Expr, profile: PhpVersion) -> Option<Value> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(Value::Int(*value)),
        ExprKind::StringLiteral(value) => Some(Value::Str(value.clone())),
        ExprKind::BoolLiteral(value) => Some(Value::Bool(*value)),
        ExprKind::ConstRef(name) => Some(match profile_constant_name(name)? {
            "PHP_VERSION" => Value::Str(profile.version_string().to_string()),
            "PHP_VERSION_ID" => Value::Int(i64::from(profile.version_id())),
            "PHP_MAJOR_VERSION" => Value::Int(i64::from(profile.major())),
            "PHP_MINOR_VERSION" => Value::Int(i64::from(profile.minor())),
            "PHP_RELEASE_VERSION" => Value::Int(i64::from(profile.release())),
            _ => return None,
        }),
        ExprKind::Not(inner) => Some(Value::Bool(!eval(inner, profile)?.truthy())),
        ExprKind::BinaryOp { left, op, right } => eval_binary(left, op, right, profile),
        ExprKind::FunctionCall { name, args } => eval_call(name, args, profile),
        _ => None,
    }
}

/// Evaluates a binary operator over profile values.
fn eval_binary(left: &Expr, op: &BinOp, right: &Expr, profile: PhpVersion) -> Option<Value> {
    // Both operands are pure, so evaluating the right side even when `&&`/`||` would
    // short-circuit cannot change anything; it only has to fold too.
    let left = eval(left, profile)?;
    let right = eval(right, profile)?;
    let result = match op {
        BinOp::And => left.truthy() && right.truthy(),
        BinOp::Or => left.truthy() || right.truthy(),
        BinOp::Xor => left.truthy() != right.truthy(),
        BinOp::StrictEq => left == right,
        BinOp::StrictNotEq => left != right,
        BinOp::Eq => loose_equal(&left, &right)?,
        BinOp::NotEq => !loose_equal(&left, &right)?,
        BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
            let (Value::Int(left), Value::Int(right)) = (left, right) else {
                return None;
            };
            match op {
                BinOp::Lt => left < right,
                BinOp::Gt => left > right,
                BinOp::LtEq => left <= right,
                _ => left >= right,
            }
        }
        _ => return None,
    };
    Some(Value::Bool(result))
}

/// php 8 `==` for the value pairs whose answer needs no numeric-string rules.
fn loose_equal(left: &Value, right: &Value) -> Option<bool> {
    match (left, right) {
        (Value::Int(left), Value::Int(right)) => Some(left == right),
        (Value::Bool(left), Value::Bool(right)) => Some(left == right),
        (Value::Str(left), Value::Str(right))
            if !is_numeric_like(left) && !is_numeric_like(right) =>
        {
            Some(left == right)
        }
        _ => None,
    }
}

/// Whether php could treat the string as numeric (then `==` compares numbers, not bytes).
fn is_numeric_like(value: &str) -> bool {
    value.trim().parse::<f64>().is_ok()
}

/// Evaluates the profile-only function calls.
fn eval_call(name: &crate::names::Name, args: &[Expr], profile: PhpVersion) -> Option<Value> {
    match global_function_name(name)?.as_str() {
        "phpversion" if args.is_empty() => Some(Value::Str(profile.version_string().to_string())),
        "str_starts_with" if args.len() == 2 => {
            let (Value::Str(haystack), Value::Str(needle)) =
                (eval(&args[0], profile)?, eval(&args[1], profile)?)
            else {
                return None;
            };
            Some(Value::Bool(haystack.starts_with(needle.as_str())))
        }
        "version_compare" if args.len() == 2 || args.len() == 3 => {
            let (Value::Str(left), Value::Str(right)) =
                (eval(&args[0], profile)?, eval(&args[1], profile)?)
            else {
                return None;
            };
            let ordering = compare_numeric_versions(&left, &right)?;
            match args.get(2) {
                None => Some(Value::Int(ordering)),
                Some(operator) => {
                    let Value::Str(operator) = eval(operator, profile)? else {
                        return None;
                    };
                    let result = match operator.as_str() {
                        "<" | "lt" => ordering < 0,
                        "<=" | "le" => ordering <= 0,
                        ">" | "gt" => ordering > 0,
                        ">=" | "ge" => ordering >= 0,
                        "==" | "eq" => ordering == 0,
                        "!=" | "<>" | "ne" => ordering != 0,
                        // php throws a ValueError for any other operator: leave it to runtime.
                        _ => return None,
                    };
                    Some(Value::Bool(result))
                }
            }
        }
        _ => None,
    }
}

/// `version_compare()` for versions made only of digits and dots, `None` for anything else
/// (php's special forms — `dev`, `alpha`, `RC`, `pl`, `-`, `+` — are left to runtime).
///
/// php compares part by part; when one version runs out, a remaining numeric part makes the
/// longer version the newer one (`version_compare('8.5', '8.5.0')` is `-1`).
fn compare_numeric_versions(left: &str, right: &str) -> Option<i64> {
    let parse = |version: &str| -> Option<Vec<u64>> {
        if version.is_empty() {
            return None;
        }
        version.split('.').map(|part| part.parse::<u64>().ok()).collect()
    };
    let left = parse(left)?;
    let right = parse(right)?;
    for index in 0..left.len().max(right.len()) {
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) if left != right => {
                return Some(if left < right { -1 } else { 1 });
            }
            (Some(_), Some(_)) => {}
            (Some(_), None) => return Some(1),
            (None, Some(_)) => return Some(-1),
            (None, None) => unreachable!("index stays below the longer length"),
        }
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{Name, NameKind};
    use crate::parser::ast::StmtKind;
    use crate::span::Span;

    fn constant(name: &str) -> Expr {
        Expr::new(
            ExprKind::ConstRef(Name::from_parts(NameKind::Unqualified, vec![name.to_string()])),
            Span::dummy(),
        )
    }

    fn call(name: &str, args: Vec<Expr>) -> Expr {
        Expr::new(
            ExprKind::FunctionCall {
                name: Name::from_parts(NameKind::Unqualified, vec![name.to_string()]),
                args,
            },
            Span::dummy(),
        )
    }

    fn binary(left: Expr, op: BinOp, right: Expr) -> Expr {
        Expr::new(
            ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) },
            Span::dummy(),
        )
    }

    fn marker() -> Vec<Stmt> {
        vec![Stmt::new(StmtKind::Break(0), Span::dummy())]
    }

    /// thecodingmachine/safe's dispatch: only the profile's own minor keeps its body.
    #[test]
    fn str_starts_with_php_version_keeps_only_the_profile_branch() {
        for (prefix, kept) in [("8.1.", false), ("8.5.", true), ("8.6.", false)] {
            let condition =
                call("str_starts_with", vec![constant("PHP_VERSION"), Expr::string_lit(prefix)]);
            let mut then_body = marker();
            prune_with_profile(PhpVersion::Php85, &condition, &mut then_body, &mut [], &mut None);
            assert_eq!(!then_body.is_empty(), kept, "prefix {prefix}");
        }
    }

    /// A true branch empties every later branch, `else` included; a false one only itself.
    #[test]
    fn elseif_chain_follows_php_evaluation_order() {
        let condition =
            binary(constant("PHP_VERSION_ID"), BinOp::GtEq, Expr::int_lit(80600));
        let mut then_body = marker();
        let mut elseif_clauses = vec![
            (binary(constant("PHP_VERSION_ID"), BinOp::GtEq, Expr::int_lit(80400)), marker()),
            (binary(constant("PHP_MAJOR_VERSION"), BinOp::StrictEq, Expr::int_lit(8)), marker()),
        ];
        let mut else_body = Some(marker());
        prune_with_profile(
            PhpVersion::Php85,
            &condition,
            &mut then_body,
            &mut elseif_clauses,
            &mut else_body,
        );
        assert!(then_body.is_empty());
        assert!(!elseif_clauses[0].1.is_empty());
        assert!(elseif_clauses[1].1.is_empty());
        assert!(else_body.unwrap().is_empty());
    }

    /// A runtime condition stops the walk: later branches may still run.
    #[test]
    fn runtime_condition_keeps_every_branch() {
        let runtime = Expr::new(ExprKind::Variable("flag".to_string()), Span::dummy());
        let mut then_body = marker();
        let mut elseif_clauses =
            vec![(binary(constant("PHP_VERSION_ID"), BinOp::Lt, Expr::int_lit(80000)), marker())];
        let mut else_body = Some(marker());
        prune_with_profile(
            PhpVersion::Php85,
            &runtime,
            &mut then_body,
            &mut elseif_clauses,
            &mut else_body,
        );
        assert!(!then_body.is_empty());
        assert!(!elseif_clauses[0].1.is_empty());
        assert!(!else_body.unwrap().is_empty());
    }

    /// `version_compare` matches php on numeric versions, including the shorter-is-older rule.
    #[test]
    fn version_compare_matches_php_on_numeric_versions() {
        assert_eq!(compare_numeric_versions("8.5", "8.5.0"), Some(-1));
        assert_eq!(compare_numeric_versions("8.5.0", "8.4.99"), Some(1));
        assert_eq!(compare_numeric_versions("8.5.0", "8.5.0"), Some(0));
        assert_eq!(compare_numeric_versions("8.5.0-dev", "8.5.0"), None);
        let condition = call(
            "version_compare",
            vec![constant("PHP_VERSION"), Expr::string_lit("8.4.0"), Expr::string_lit(">=")],
        );
        assert_eq!(fold_profile_condition(&condition, PhpVersion::Php85), Some(true));
        assert_eq!(fold_profile_condition(&condition, PhpVersion::Php83), Some(false));
    }

    /// Literal-only conditions are not this pass's business, nor are unknown operators.
    #[test]
    fn conditions_without_profile_symbols_are_left_alone() {
        assert_eq!(fold_profile_condition(&Expr::int_lit(0), PhpVersion::Php85), None);
        let bad_operator = call(
            "version_compare",
            vec![constant("PHP_VERSION"), Expr::string_lit("8.4.0"), Expr::string_lit("~")],
        );
        assert_eq!(fold_profile_condition(&bad_operator, PhpVersion::Php85), None);
    }
}

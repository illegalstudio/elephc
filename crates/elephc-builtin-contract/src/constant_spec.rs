//! Purpose:
//! Defines PHP global-constant identity and backend-neutral predefined-constant contracts.
//!
//! Called from:
//! - Shared constant catalog declarations (`crate::catalog_constants`,
//!   `crate::catalog_constants_curl`).
//! - The compiler's checker, prescan, and name resolver, and Magician's constant evaluator,
//!   which all read this single table instead of private copies.
//!
//! Key details:
//! - The catalog carries the VALUE, so both backends resolve a predefined constant from the
//!   same data. Values that depend on the compile target or the selected PHP profile are
//!   marked `TargetDependent` and computed by each backend under the catalogued name.
//! - Class constants (`PDO::ATTR_*`) are not global constants and do not belong here; PHP's
//!   own `ReflectionExtension::getConstants()` agrees.

use crate::{BuiltinId, PhpModule, PhpVersion};

/// Value of a predefined global constant.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConstValue {
    /// PHP `int`.
    Int(i64),
    /// PHP `float`.
    Float(f64),
    /// PHP `string`.
    Str(&'static str),
    /// PHP `bool`.
    Bool(bool),
    /// PHP `null`.
    Null,
    /// A stream resource wrapping a fixed file descriptor (`STDIN`, `STDOUT`, `STDERR`).
    StreamResource(i64),
    /// Computed per compile target or PHP profile (`PHP_OS`, `PHP_VERSION_ID`,
    /// `DIRECTORY_SEPARATOR`, `FNM_NOESCAPE`, `ICONV_IMPL`, ...). The backend owns the value;
    /// the catalog owns the name and the type.
    TargetDependent(ConstType),
}

/// PHP type of a constant whose value the backend computes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConstType {
    /// PHP `null`.
    Null,
    /// PHP `int`.
    Int,
    /// PHP `float`.
    Float,
    /// PHP `string`.
    Str,
    /// PHP `bool`.
    Bool,
}

impl ConstValue {
    /// Returns the PHP type this value has on every backend.
    pub const fn php_type(self) -> ConstType {
        match self {
            Self::Int(_) | Self::StreamResource(_) => ConstType::Int,
            Self::Float(_) => ConstType::Float,
            Self::Str(_) => ConstType::Str,
            Self::Bool(_) => ConstType::Bool,
            Self::Null => ConstType::Null,
            Self::TargetDependent(ty) => ty,
        }
    }
}

/// How the compiler provides a global constant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConstantRoute {
    /// Registered unconditionally by the checker, prescan, and name resolver from this catalog.
    Predefined,
    /// Declared by an injected elephc prelude (`MYSQLI_*`, `IMG_*`); present only when that
    /// prelude is injected.
    Prelude,
    /// Defined at runtime by an elephc mechanism rather than predefined (`SID`).
    Dynamic,
}

/// Canonical backend-neutral contract for one PHP global constant.
#[derive(Clone, Copy, Debug)]
pub struct ConstantContract {
    /// Stable identity derived from the exact constant name (constants are case-sensitive).
    pub id: BuiltinId,
    /// Constant name as PHP spells it, e.g. `JSON_PRETTY_PRINT`.
    pub name: &'static str,
    /// PHP module (php-src extension) that owns this name, or `Elephc`.
    pub module: PhpModule,
    /// First PHP minor release that ships this name; `None` means every supported profile.
    pub since: Option<PhpVersion>,
    /// Value on every backend, or the backend-computed marker.
    pub value: ConstValue,
    /// How the compiler provides the constant.
    pub route: ConstantRoute,
    /// Whether strict-PHP hides this elephc-only surface.
    pub extension: bool,
    /// Whether this constant is compiler/runtime-internal, never PHP-visible.
    pub internal: bool,
    /// PHP deprecation reason (e.g. `"as it had no effect since 5.1.2"`) when PHP marks this
    /// constant `#[\Deprecated]`; `None` when it is not deprecated. The deprecation warning is
    /// emitted at run time when the constant is evaluated, exactly like reference PHP.
    pub deprecation: Option<&'static str>,
}

/// Returns PHP's registration key: only namespace bytes are ASCII case-insensitive.
///
/// `define()` preserves every leading separator in its name; a lookup removes one
/// separately. Keeping definition and lookup keys distinct mirrors zend_constants.c.
pub fn constant_definition_key(name: &str) -> String {
    match name.rfind('\\') {
        Some(split) => format!("{}{}", name[..split].to_ascii_lowercase(), &name[split..]),
        None => name.to_string(),
    }
}

/// Returns PHP's fetch key after removing exactly one root separator.
///
/// `true`, `false` and `null` fetch case-insensitively and ignore any remaining
/// leading separators — host PHP reads the predefined `FALSE` for `constant('false')`,
/// `constant('\false')` and `constant('\\false')` alike — so they fold to their
/// catalog spelling; every other name keeps its case and all but one separator.
pub fn constant_lookup_key(name: &str) -> String {
    let stripped = name.strip_prefix('\\').unwrap_or(name);
    let literal = stripped.trim_start_matches('\\');
    if literal.eq_ignore_ascii_case("true") {
        return "TRUE".to_string();
    }
    if literal.eq_ignore_ascii_case("false") {
        return "FALSE".to_string();
    }
    if literal.eq_ignore_ascii_case("null") {
        return "NULL".to_string();
    }
    constant_definition_key(stripped)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Definitions retain separators; fetches remove one; only namespaces ignore case,
    /// except `true`/`false`/`null` which fetch case-insensitively past any separator.
    #[test]
    fn constant_keys_match_php_registration_and_lookup() {
        for (name, defined, fetched) in [
            ("FOO", "FOO", "FOO"),
            (r"\FOO", r"\FOO", "FOO"),
            (r"\\FOO", r"\\FOO", r"\FOO"),
            (r"App\Sub\X", r"app\sub\X", r"app\sub\X"),
            (r"\App\Sub\x", r"\app\sub\x", r"app\sub\x"),
            ("false", "false", "FALSE"),
            (r"\nUlL", r"\nUlL", "NULL"),
            (r"\\false", r"\\false", "FALSE"),
            ("tRuE", "tRuE", "TRUE"),
        ] {
            assert_eq!(constant_definition_key(name), defined);
            assert_eq!(constant_lookup_key(name), fetched);
        }
        assert_ne!(constant_definition_key(r"app\X"), constant_definition_key(r"APP\x"));
    }
}

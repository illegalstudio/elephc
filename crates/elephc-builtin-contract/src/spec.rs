//! Purpose:
//! Defines the backend-neutral PHP surface contract for one builtin.
//!
//! Called from:
//! - Shared catalog declarations.
//! - Compiler and Magician registries when assembling backend-specific views.
//!
//! Key details:
//! - All fields use static, allocation-free data so contracts can be embedded in
//!   inventory submissions and generated runtime metadata.
//! - Compiler/EvalIR hooks and concrete runtime symbols do not belong here.

use crate::{BuiltinId, PhpModule, PhpVersion};

/// Functional area used for catalog organization and documentation routing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    /// String manipulation builtins.
    String,
    /// Array and collection builtins.
    Array,
    /// Mathematical and numeric builtins.
    Math,
    /// Filesystem, stream, and general I/O builtins.
    Io,
    /// System, process, environment, JSON, and time builtins.
    System,
    /// Type inspection and conversion builtins.
    Types,
    /// Callable and reflection-adjacent builtins.
    Callables,
    /// SPL builtins.
    Spl,
    /// Pointer and buffer extension builtins.
    Pointers,
    /// `ext/curl` builtins. Every member is `internal: true`: the PHP-visible
    /// `curl_*` names are elephc-PHP wrappers declared by the curl prelude,
    /// and these are the raw `__elephc_curl_*` entry points they call.
    Curl,
    /// Date and time surfaces: the `date_*` / `timezone_*` procedural family the name
    /// resolver rewrites onto the DateTime classes, and the tz prelude.
    Date,
    /// `ext/calendar` procedural functions, rewritten onto the synthetic calendar bodies.
    Calendar,
    /// `ext/mysqli` procedural functions declared by the mysqli prelude.
    Mysqli,
    /// PDO procedural functions declared by the PDO prelude.
    Pdo,
    /// `--web` surfaces declared by the web prelude: sessions, cookies, ini access.
    Web,
    /// Image surfaces declared by the image prelude: GD, Exif, Imagick, Gmagick, Cairo.
    Image,
    /// `opcache_*` compatibility surface declared by the OPcache prelude.
    Opcache,
    /// `ext/xml` and `ext/xmlwriter` surfaces declared by the xml prelude (plus the one
    /// registry builtin `xml_parse_into_struct`).
    Xml,
    /// `ext/tidy` surface declared by the tidy prelude over the `elephc_tidy` bridge.
    Tidy,
    /// `ext/filter` surface declared by the filter prelude over the `elephc_filter` bridge.
    Filter,
    /// `ext/ftp` surface declared by the ftp prelude over the `elephc_ftp` bridge.
    Ftp,
    /// The `ext/random` surface declared by the random prelude: its procedural functions,
    /// `Random\*` classes, `MT_RAND_*` constants, and internal helpers.
    Random,
    /// The `ext/sodium` procedural surface backed by the `elephc_sodium` bridge and the
    /// managed `libsodium` native package.
    Sodium,
    /// The core `password` extension's Argon2 provider, implemented over `elephc_sodium`.
    Password,
    /// The managed ICU-backed `ext/intl` procedural surface.
    Intl,
}

/// Describes how a PHP-visible catalog entry reaches executable behavior.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuiltinKind {
    /// Ordinary function-like builtin using normal call argument semantics.
    Function,
    /// PHP language construct with lazy or lvalue-specific semantics.
    LanguageConstruct,
    /// Catalog name whose call syntax is lowered through a dedicated AST/EIR node.
    DedicatedSyntax,
    /// Function supplied by an injected elephc-PHP prelude.
    PreludeProvided,
    /// PHP function the name resolver rewrites into a constructor or method call on a builtin
    /// class before type checking (the `date_*` and `cal_*` procedural families).
    NameResolverRewrite,
}

/// Backend-neutral PHP type spelling used by builtin signatures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeSpec {
    /// PHP `int`.
    Int,
    /// PHP `float`.
    Float,
    /// PHP `string`.
    Str,
    /// PHP `bool`.
    Bool,
    /// PHP `object`.
    Object,
    /// A fully qualified PHP class or interface name.
    Class(&'static str),
    /// A parameter or return position with no PHP type declaration.
    Untyped,
    /// PHP singleton `true`.
    True,
    /// PHP singleton `false`, distinct from the broader `bool` type.
    False,
    /// PHP singleton `null`, including an explicit null alternative in a union.
    Null,
    /// PHP union with all alternatives retained in the shared declaration.
    Union(&'static [TypeSpec]),
    /// PHP `mixed` or a shape refined by a backend-specific checker.
    Mixed,
    /// PHP `array` (element shape left to the backend checker).
    Array,
    /// PHP nullable type `?T`.
    Nullable(&'static TypeSpec),
    /// PHP `void` in return position.
    Void,
    /// elephc `pointer` — a raw address, not a PHP type.
    ///
    /// Present because a declaration that cannot say what a builtin returns does not become
    /// silent, it becomes WRONG: the `Area::Pointers` builtins whose check hook returns
    /// `PhpType::Pointer` otherwise have to declare `Mixed`, and every consumer that reads the
    /// DECLARED type rather than the checked one — the PHP-type conversion, the generated docs,
    /// and the result-type fallback lowering takes when it cannot identify a call — then gets
    /// `mixed` for an address, and hands codegen a boxed cell where a raw address belongs.
    ///
    /// A `check` hook makes the declared type non-authoritative, not unused.
    Ptr,
    /// PHP `callable`, as the owned runtime descriptor it lowers to.
    ///
    /// Same reason as `Ptr`: `__elephc_normalize_callable` checks as `PhpType::Callable`, whose
    /// representation is a descriptor rather than a boxed cell.
    Callable,
    /// PHP resource value kind, which is not a userland type-hint keyword.
    Resource,
}

/// Static PHP value used as an optional builtin parameter default.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DefaultSpec {
    /// PHP `null`.
    Null,
    /// Literal integer.
    Int(i64),
    /// Literal boolean.
    Bool(bool),
    /// Literal float.
    Float(f64),
    /// UTF-8 string literal.
    Str(&'static str),
    /// `PHP_INT_MAX` target sentinel.
    IntMax,
    /// Profile-selected `E_ALL` error mask.
    ErrorAll,
    /// Empty indexed array.
    EmptyArray,
    /// A named global constant used as the default (`IMG_BILINEAR_FIXED`, `E_USER_NOTICE`).
    Constant(&'static str),
    /// Verbatim PHP source of a non-literal default expression a prelude declares.
    Expr(&'static str),
    /// Class constant or enum case such as `Pcntl\\QosClass::Default`.
    ClassConstant {
        /// Fully qualified PHP class or enum name without a leading slash.
        class: &'static str,
        /// PHP-visible constant or case name.
        name: &'static str,
    },
}

/// Whether one PHP parameter receives a value or caller-addressable storage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PassingMode {
    /// Ordinary by-value parameter.
    Value,
    /// By-reference parameter that must bind writable caller storage.
    ByReference,
}

/// Neutral metadata for one fixed PHP builtin parameter.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ParamSpec {
    /// PHP-visible named-argument key.
    pub name: &'static str,
    /// Declared PHP parameter type.
    pub ty: TypeSpec,
    /// Optional default value.
    pub default: Option<DefaultSpec>,
    /// Compatibility mirror of `passing` used by current registry consumers.
    pub by_ref: bool,
}

/// Backend-neutral callable signature selected for one catalog consumer.
///
/// Most consumers use the canonical contract fields directly. A small number
/// of runtime surfaces retain a deliberate compatibility profile while their
/// implementation differs from the canonical shared signature.
#[derive(Clone, Copy, Debug)]
pub struct BuiltinSignature {
    /// Fixed parameters in PHP source order.
    pub params: &'static [ParamSpec],
    /// PHP-visible variadic parameter name, when present.
    pub variadic: Option<&'static str>,
    /// Explicit required-parameter count for non-trailing default shapes.
    pub required_param_count: Option<usize>,
}

impl BuiltinSignature {
    /// Returns the number of required parameters represented by this profile.
    pub fn required_param_count(self) -> usize {
        self.required_param_count.unwrap_or_else(|| {
            self.params
                .iter()
                .take_while(|param| param.default.is_none())
                .count()
        })
    }
}

impl ParamSpec {
    /// Returns the normalized passing mode for this parameter.
    pub const fn passing(self) -> PassingMode {
        if self.by_ref {
            PassingMode::ByReference
        } else {
            PassingMode::Value
        }
    }
}

/// Optional native/runtime capability needed by a builtin surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuiltinRequirement {
    /// Statically linked Rust bridge library.
    Bridge(&'static str),
    /// Managed or generated runtime capability selected independently of bridges.
    RuntimeCapability(&'static str),
    /// Native library linked on every supported platform when required.
    SystemLibrary(&'static str),
    /// Native library linked only by the macOS target.
    MacOsLibrary(&'static str),
}

/// Deprecation message and the first affected compatibility profile, when versioned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BuiltinDeprecation {
    /// Human-readable reason retained by signatures and documentation exporters.
    pub message: &'static str,
    /// First deprecated profile; `None` preserves an unversioned legacy declaration.
    pub since: Option<PhpVersion>,
}

impl BuiltinDeprecation {
    /// Describes an existing deprecation without a profile boundary.
    pub const fn always(message: &'static str) -> Self {
        Self { message, since: None }
    }

    /// Describes a deprecation beginning with the selected PHP release.
    pub const fn since(since: PhpVersion, message: &'static str) -> Self {
        Self { message, since: Some(since) }
    }

    /// Reports whether this deprecation applies to the selected compatibility profile.
    pub fn is_active_for(self, version: PhpVersion) -> bool {
        self.since.is_none_or(|since| version >= since)
    }

    /// Formats php-src's runtime deprecation of the function `name`, or `None` when the
    /// deprecation has no profile boundary.
    ///
    /// php-src appends `, <reason>` only when the stub names one: `assert_options()` reads
    /// `Function assert_options() is deprecated since 8.3`.
    pub fn function_message(self, name: &str) -> Option<String> {
        let since = self.since?;
        Some(if self.message.is_empty() {
            format!("Function {name}() is deprecated since {}", since.as_str())
        } else {
            format!("Function {name}() is deprecated since {}, {}", since.as_str(), self.message)
        })
    }
}

/// Canonical backend-neutral contract for one PHP builtin catalog entry.
#[derive(Clone, Copy, Debug)]
pub struct BuiltinContract {
    /// Stable identity shared by backend implementation bindings.
    pub id: BuiltinId,
    /// Canonical lowercase PHP name without a leading namespace separator.
    pub name: &'static str,
    /// Functional catalog area.
    pub area: Area,
    /// PHP module (php-src extension) that owns this name, or `Elephc` for elephc-only surfaces.
    pub module: PhpModule,
    /// First PHP minor release that ships this name, when newer than the oldest supported
    /// profile (PHP 8.0); `None` means every supported profile has it.
    pub since: Option<PhpVersion>,
    /// Function, construct, dedicated syntax, or prelude surface classification.
    pub kind: BuiltinKind,
    /// Fixed parameters in PHP source order.
    pub params: &'static [ParamSpec],
    /// PHP-visible variadic parameter name, when present.
    pub variadic: Option<&'static str>,
    /// Whether the variadic parameter is declared by reference (`&...$vars`).
    pub variadic_by_ref: bool,
    /// Optional supported minimum-arity override.
    pub min_args: Option<usize>,
    /// Optional supported maximum-arity override.
    pub max_args: Option<usize>,
    /// Optional exact arity diagnostic override.
    pub arity_error: Option<&'static str>,
    /// Declared PHP return type before backend-specific refinement.
    pub returns: TypeSpec,
    /// Whether the PHP function returns caller-addressable storage.
    pub by_ref_return: bool,
    /// Short generated-documentation summary.
    pub summary: &'static str,
    /// PHP examples included in generated documentation.
    pub examples: &'static [&'static str],
    /// PHP manual fragment, when one exists.
    pub php_manual: Option<&'static str>,
    /// Deprecation metadata, including its compatibility-profile boundary when applicable.
    pub deprecation: Option<BuiltinDeprecation>,
    /// Whether strict-PHP hides this elephc-only surface.
    pub extension: bool,
    /// Whether this contract is compiler/runtime-internal and not PHP-visible.
    pub internal: bool,
    /// Fixed neutral runtime or bridge requirements.
    pub requirements: &'static [BuiltinRequirement],
}

impl BuiltinContract {
    /// Returns the canonical callable signature stored on this contract.
    pub const fn signature(&self) -> BuiltinSignature {
        BuiltinSignature {
            params: self.params,
            variadic: self.variadic,
            required_param_count: None,
        }
    }

    /// Returns the string parameters php hands to libc as C strings, in the order php checks them.
    ///
    /// Each one is refused when it holds an embedded NUL byte, by throwing `ValueError` or by
    /// answering `false` according to its `PathNulPolicy`. Both backends read this one table.
    pub fn path_arguments(&self) -> &'static [crate::PathArgument] {
        crate::path_arguments::arguments(self.id)
    }

    /// Returns the fixed PHP parameter names that can contain callable descriptors.
    pub fn callback_parameter_names(&self) -> &'static [&'static str] {
        crate::callback_parameters::names(self.id)
    }

    /// Returns the shared policy for automatic comparison or an explicit identity mode.
    pub fn comparison_policy(&self) -> Option<crate::ComparisonPolicy> {
        crate::comparison_policy::policy(self.id)
    }
}

#[cfg(test)]
mod deprecation_tests {
    use super::*;

    /// The fileinfo contract activates deprecation at PHP 8.5 without changing older profiles.
    #[test]
    fn finfo_close_deprecation_has_a_profile_boundary() {
        let deprecation = crate::lookup("finfo_close").unwrap().deprecation.unwrap();
        assert_eq!(deprecation.since, Some(PhpVersion::Php85));
        assert!(!deprecation.is_active_for(PhpVersion::Php84));
        assert!(deprecation.is_active_for(PhpVersion::Php85));
        assert!(BuiltinDeprecation::always("legacy").is_active_for(PhpVersion::Php84));
    }
}

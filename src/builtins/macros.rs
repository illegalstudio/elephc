//! Purpose:
//! Provides the `builtin!` declarative macro used to join compiler semantics to
//! dependency-neutral builtin contracts at link time.
//!
//! Called from:
//! - Each `crate::builtins::<area>::<name>` leaf file via `#[macro_use]` on this module.
//!
//! Key details:
//! - This module is included with `#[macro_use]` so the macro is available crate-wide
//!   without explicit import at every call site.
//! - Production home files repeat no PHP-visible name/signature/default/docs metadata.
//! - The full metadata form remains only for focused inline test probes.
//!
//! Example:
//! ```ignore
//! builtin! {
//!     contract: "strlen",
//!     semantics: string_length_semantics(),
//! }
//! ```

/// Generates a backend-neutral EIR lowering that forwards raw normalized operands to a
/// typed runtime target.
///
/// The target owns argument ABI normalization and result typing; the surrounding call site
/// still applies the contract's result ownership and source-order temporary cleanup. This is
/// the read-only runtime-call path: it avoids materializing builtin-call operand pins and
/// copies that a leaf helper does not need.
#[macro_export]
macro_rules! eir_runtime_lowering {
    ($lower:ident, $target:expr) => {
        /// Lowers this builtin through its typed runtime target with raw operands.
        fn $lower(
            ctx: &mut dyn $crate::builtins::semantics::BuiltinLoweringContext,
            call: &$crate::builtins::semantics::NormalizedBuiltinCall<'_>,
        ) -> Result<
            $crate::builtins::semantics::LoweredBuiltinValue,
            $crate::builtins::semantics::BuiltinLoweringError,
        > {
            Ok(ctx.emit_runtime_call(
                $crate::ir::RuntimeCallTarget::Function($target),
                call.operands.to_vec(),
                call.result_type.clone(),
                $target.effects(),
                Some(call.span),
            ))
        }
    };
}

/// Registers a PHP builtin descriptor into the `inventory`-based registry.
///
/// Production fields are `contract`, optional `check`, optional `lazy_check`,
/// `semantics`, optional `path_args`, and optional source-dependent `requirements`, in that
/// order. Surface metadata comes from `elephc-builtin-contract`.
///
/// `path_args` (optional `&'static [PathArgument]`, default empty) lists the string arguments
/// that must not contain a NUL byte; the shared registry lowering guards them (see
/// `crate::builtins::semantics::PathArgument`).
///
/// `lazy_check` (optional `bool`, default `false`) skips the registry's standard pre-inference
/// loop before calling the `check` hook. Use when the check hook must control argument
/// inference order (e.g., to pass object-element type hints to an unannotated closure before
/// `infer_type` is called on it). When `true`, the check hook is responsible for calling
/// `infer_type` on each argument as needed.
///
/// The longer metadata form below exists only for inventory-focused unit-test probes.
#[macro_export]
macro_rules! builtin {
    // Shared-contract binding: backend-neutral surface metadata lives in
    // `elephc-builtin-contract`; the AOT home file supplies only compiler behavior.
    (
        contract: $name:expr,
        $(check: $check:expr,)?
        $(lazy_check: $lazy_check:expr,)?
        semantics: $semantics:expr,
        $(path_args: $path_args:expr,)?
        $(requirements: $requirements:expr)?
        $(,)?) => {
        inventory::submit! {
            $crate::builtins::spec::BuiltinSpec {
                contract: $crate::builtins::spec::BuiltinContractRef::Shared(
                    elephc_builtin_contract::BuiltinId::from_canonical_name($name),
                ),
                path_arguments: builtin!(@opt_path_args $($path_args)?),
                semantics: $crate::builtins::semantics::with_registry_requirement_resolver(
                    $crate::builtins::semantics::with_registry_checker_contract(
                        $semantics,
                        builtin!(@opt_fn $($check)?),
                        builtin!(@opt_bool $($lazy_check)?),
                    ),
                    builtin!(@opt_requirements_fn $($requirements)?),
                ),
            }
        }
    };

    // Test-only entry rule: all fields in canonical order; optional fields handled via helper rules.
    // The last optional field `internal` has no required trailing comma so that
    //   `internal: true }` works without a final comma in the invocation.
    (
        name: $name:expr,
        area: $area:ident,
        params: [ $($params:tt)* ],
        $(variadic: $variadic:expr,)?
        $(min_args: $min_args:expr,)?
        $(max_args: $max_args:expr,)?
        $(arity_error: $arity_error:expr,)?
        returns: $returns:ident,
        $(by_ref_return: $by_ref_return:expr,)?
        $(check: $check:expr,)?
        $(lazy_check: $lazy_check:expr,)?
        semantics: $semantics:expr,
        $(requirements: $requirements:expr,)?
        summary: $summary:expr,
        $(examples: $examples:expr,)?
        $(php_manual: $php_manual:expr,)?
        $(deprecation: $deprecation:expr,)?
        $(extension: $extension:expr,)?
        $(internal: $internal:expr)?
        $(,)?
    ) => {
        inventory::submit! {
            $crate::builtins::spec::BuiltinSpec {
                contract: $crate::builtins::spec::BuiltinContractRef::Inline(
                    elephc_builtin_contract::BuiltinContract {
                        id: elephc_builtin_contract::BuiltinId::from_canonical_name($name),
                        name: $name,
                        area: $crate::builtins::spec::Area::$area,
                        // An inline contract is, by construction, outside the shared
                        // catalog, so it can only describe an elephc-only surface.
                        module: elephc_builtin_contract::PhpModule::Elephc,
                        since: None,
                        kind: elephc_builtin_contract::BuiltinKind::Function,
                        params: {
                            const PARAMS: &[$crate::builtins::spec::ParamSpec] =
                                builtin!(@params [ $($params)* ] -> []);
                            PARAMS
                        },
                        variadic: builtin!(@opt_str $($variadic)?),
                        variadic_by_ref: false,
                        max_args: builtin!(@opt_usize $($max_args)?),
                        min_args: builtin!(@opt_usize $($min_args)?),
                        arity_error: builtin!(@opt_str $($arity_error)?),
                        returns: $crate::builtins::spec::TypeSpec::$returns,
                        by_ref_return: builtin!(@opt_bool $($by_ref_return)?),
                        summary: $summary,
                        examples: builtin!(@opt_examples $($examples)?),
                        php_manual: builtin!(@opt_str $($php_manual)?),
                        deprecation: builtin!(@opt_str $($deprecation)?),
                        extension: builtin!(@opt_bool $($extension)?),
                        internal: builtin!(@opt_bool $($internal)?),
                        requirements: &[],
                    }
                ),
                semantics: $crate::builtins::semantics::with_registry_requirement_resolver(
                    $crate::builtins::semantics::with_registry_checker_contract(
                        $semantics,
                        builtin!(@opt_fn $($check)?),
                        builtin!(@opt_bool $($lazy_check)?),
                    ),
                    builtin!(@opt_requirements_fn $($requirements)?),
                ),
                path_arguments: &[],
            }
        }
    };

    // @params muncher: accumulator-style recursive parser for the params list.
    // Arms with a leading `ref` keyword must appear BEFORE the normal arms so the
    // keyword is consumed as the by-reference marker before the normal name-match fires.

    // Done: emit the accumulated ParamSpec list as a const-promotable slice.
    (@params [] -> [$($acc:tt)*]) => { &[ $($acc)* ] };

    // by-ref param WITH default.
    (@params [ ref $pname:tt : $pty:ident = $pdefault:expr $(, $($rest:tt)*)? ] -> [$($acc:tt)*]) => {
        builtin!(@params [ $($($rest)*)? ] -> [ $($acc)*
            $crate::builtins::spec::ParamSpec {
                name: builtin!(@name_str $pname),
                ty: $crate::builtins::spec::TypeSpec::$pty,
                default: Some($pdefault),
                by_ref: true,
            },
        ])
    };

    // by-ref param WITHOUT default.
    (@params [ ref $pname:tt : $pty:ident $(, $($rest:tt)*)? ] -> [$($acc:tt)*]) => {
        builtin!(@params [ $($($rest)*)? ] -> [ $($acc)*
            $crate::builtins::spec::ParamSpec {
                name: builtin!(@name_str $pname),
                ty: $crate::builtins::spec::TypeSpec::$pty,
                default: None,
                by_ref: true,
            },
        ])
    };

    // normal param WITH default.
    (@params [ $pname:tt : $pty:ident = $pdefault:expr $(, $($rest:tt)*)? ] -> [$($acc:tt)*]) => {
        builtin!(@params [ $($($rest)*)? ] -> [ $($acc)*
            $crate::builtins::spec::ParamSpec {
                name: builtin!(@name_str $pname),
                ty: $crate::builtins::spec::TypeSpec::$pty,
                default: Some($pdefault),
                by_ref: false,
            },
        ])
    };

    // normal param WITHOUT default.
    (@params [ $pname:tt : $pty:ident $(, $($rest:tt)*)? ] -> [$($acc:tt)*]) => {
        builtin!(@params [ $($($rest)*)? ] -> [ $($acc)*
            $crate::builtins::spec::ParamSpec {
                name: builtin!(@name_str $pname),
                ty: $crate::builtins::spec::TypeSpec::$pty,
                default: None,
                by_ref: false,
            },
        ])
    };

    // Helper: convert a param-name token to a &'static str.
    // Handles raw identifiers (e.g. r#break → "break") and explicit string literals.
    // Raw identifiers that are Rust keywords must be listed explicitly because
    // `stringify!(r#keyword)` preserves the `r#` prefix on some Rust toolchains.
    (@name_str r#break) => { "break" };
    (@name_str r#continue) => { "continue" };
    (@name_str r#type) => { "type" };
    (@name_str r#match) => { "match" };
    (@name_str r#return) => { "return" };
    (@name_str r#use) => { "use" };
    (@name_str r#mod) => { "mod" };
    (@name_str r#fn) => { "fn" };
    (@name_str r#let) => { "let" };
    (@name_str r#move) => { "move" };
    (@name_str r#ref) => { "ref" };
    (@name_str r#static) => { "static" };
    (@name_str r#const) => { "const" };
    (@name_str r#trait) => { "trait" };
    (@name_str r#impl) => { "impl" };
    (@name_str r#where) => { "where" };
    (@name_str r#as) => { "as" };
    (@name_str r#in) => { "in" };
    (@name_str r#loop) => { "loop" };
    // Fallback: a normal identifier, stringified as-is.
    (@name_str $name:ident) => { stringify!($name) };
    // Explicit string literal (for future use if needed).
    (@name_str $name:literal) => { $name };

    // Helper: optional DefaultSpec — present wraps in Some, absent yields None.
    // Users write the full DefaultSpec path: `DefaultSpec::Null`, `DefaultSpec::Int(5)`, etc.
    (@default $val:expr) => { Some($val) };
    (@default) => { None };

    // Helper: optional &'static str — present yields Some, absent yields None.
    (@opt_str $val:expr) => { Some($val) };
    (@opt_str) => { None };

    // Helper: optional usize (max_args override) — present yields Some, absent yields None.
    (@opt_usize $val:expr) => { Some($val) };
    (@opt_usize) => { None };

    // Helper: optional bool — present yields the value, absent yields false.
    (@opt_bool $val:expr) => { $val };
    (@opt_bool) => { false };

    // Helper: optional CheckFn — present yields Some, absent yields None.
    (@opt_fn $val:expr) => { Some($val) };
    (@opt_fn) => { None };

    // Helper: optional source-dependent requirement resolver.
    (@opt_requirements_fn $val:expr) => { Some($val) };
    (@opt_requirements_fn) => { None };

    // Helper: optional NUL-byte path arguments — present yields the slice, absent yields empty.
    (@opt_path_args $val:expr) => { $val };
    (@opt_path_args) => { &[] };

    // Helper: optional examples slice — present yields the value, absent yields empty slice.
    (@opt_examples $val:expr) => { $val };
    (@opt_examples) => { &[] };
}

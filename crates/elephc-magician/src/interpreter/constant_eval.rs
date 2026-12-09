//! Purpose:
//! Evaluates EvalIR constants, dynamic constant fetches, predefined constants, and magic constants.
//!
//! Called from:
//! - `crate::interpreter::eval_expr()` for constant and magic-constant expression nodes.
//!
//! Key details:
//! - Registered AOT constants override the standalone predefined fallback inventory.
//! - AOT user constants live in their own registry and materialize a fresh value per read.
//! - Magic file and directory values come from the current eval call-site context.
//! - Reads of deprecated predefined constants (`DATE_RFC7231`, `MT_RAND_PHP`) raise
//!   `E_DEPRECATED` from the fetch, including through `constant()`.
//! - An undefined constant throws PHP's catchable `Error` (`Undefined constant "NAME"`, the
//!   namespaced name when a namespaced read falls back to a missing global one).

use super::*;
use elephc_builtin_contract::ConstValue;
use crate::context::{EvalNativeGlobalConstant, EvalNativeUserConstant};

/// Converts one EvalIR constant into a runtime-cell handle.
pub(super) fn eval_const(
    value: &EvalConst,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match value {
        EvalConst::Null => values.null(),
        EvalConst::Bool(value) => values.bool_value(*value),
        EvalConst::Int(value) => values.int(*value),
        EvalConst::Float(value) => values.float(*value),
        EvalConst::String(value) => values.string_literal(value),
        EvalConst::Bytes(value) => values.string_literal_bytes(value),
    }
}

/// Raises PHP's `E_DEPRECATED` for a read of a deprecated predefined global constant
/// (`DATE_RFC7231`, `MT_RAND_PHP`) under the active eval profile.
///
/// php-src reports it from the fetch itself, so `constant()` reports it too.
fn eval_report_constant_deprecation(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(deprecation) = elephc_builtin_contract::global_constant_deprecation(name) else {
        return Ok(());
    };
    if deprecation.applies_to_version_id(crate::eval_php_profile::eval_php_version_id())
        && !context.capture_deprecation(deprecation.message)
    {
        eval_dispatch_php_error(deprecation.message, E_DEPRECATED, context, values)?;
    }
    Ok(())
}

/// Borrows one eval-defined dynamic constant until its expression consumer takes a copy, or
/// throws PHP's `Error` for an undefined constant.
pub(super) fn eval_const_fetch(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match eval_const_lookup(name, context, values)? {
        Some(value) => Ok(value),
        None => eval_throw_undefined_constant(name, context, values),
    }
}

/// Fetches a namespaced constant and falls back to the global constant namespace. php-src
/// names the namespaced constant when neither exists.
pub(super) fn eval_namespaced_const_fetch(
    name: &str,
    fallback_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // A user constant in the namespace shadows the global one; the global fallback reports
    // its own deprecation.
    if let Some(value) = eval_const_lookup(name, context, values)? {
        return Ok(value);
    }
    match eval_const_lookup(fallback_name, context, values)? {
        Some(value) => Ok(value),
        None => eval_throw_undefined_constant(name, context, values),
    }
}

/// Returns global constant `name`, raising its deprecation, or `None` when it is undefined.
fn eval_const_lookup(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    // php-src raises a predefined constant's deprecation from the fetch that finds it, so a
    // name that is not defined here (an extension the program does not load) only throws.
    if let Some(value) = context.native_global_constant(name) {
        let value = eval_native_global_constant(value, values)?;
        return eval_report_found_constant_deprecation(name, value, context, values);
    }
    if let Some(value) = context.native_user_constant(name) {
        return eval_native_user_constant(value, values).map(Some);
    }
    if let Some(value) = eval_predefined_constant(name, values)? {
        return eval_report_found_constant_deprecation(name, value, context, values);
    }
    Ok(context.constant(name))
}

/// Raises the deprecation of predefined constant `name`, which the fetch found as `value`, and
/// returns the value (released if the handler throws).
fn eval_report_found_constant_deprecation(
    name: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if let Err(status) = eval_report_constant_deprecation(name, context, values) {
        if !value.is_borrowed() {
            let _ = values.release(value);
        }
        return Err(status);
    }
    Ok(Some(value))
}

/// Throws PHP's `Error: Undefined constant "NAME"`.
fn eval_throw_undefined_constant<T>(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_error(&format!("Undefined constant \"{}\"", name.trim_start_matches('\\')), context, values)
}

/// Materializes one registered AOT global constant into a fresh runtime cell.
pub(in crate::interpreter) fn eval_native_global_constant(
    value: &EvalNativeGlobalConstant,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match value {
        EvalNativeGlobalConstant::Null => values.null(),
        EvalNativeGlobalConstant::Bool(value) => values.bool_value(*value),
        EvalNativeGlobalConstant::Int(value) => values.int(*value),
        EvalNativeGlobalConstant::Float(value) => values.float(*value),
        EvalNativeGlobalConstant::String(value) => values.string(value),
        EvalNativeGlobalConstant::Bytes(value) => values.string_bytes_value(value),
        EvalNativeGlobalConstant::Resource(value) => values.resource(*value),
    }
}

/// Materializes one registered AOT user constant into a fresh runtime cell.
///
/// Array constants allocate a brand-new boxed array on every read, so an eval fragment that
/// mutates the fetched value never writes through to the retained compiler metadata and never
/// shares storage with a previous fetch.
pub(in crate::interpreter) fn eval_native_user_constant<V: RuntimeValueOps>(
    value: &EvalNativeUserConstant,
    values: &mut V,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match value {
        EvalNativeUserConstant::Scalar(value) => eval_native_global_constant(value, values),
        EvalNativeUserConstant::Array(elements) => {
            materialize_native_callable_array_default_elements(
                elements,
                values,
                eval_native_user_constant_element::<V>,
            )
        }
    }
}

/// Materializes one element of an AOT user array constant without an eval context.
///
/// AOT only materializes literal scalars and nested arrays inside a constant array, and the
/// registration ABI rejects an object element at any depth before storing, so an object here
/// is unreachable; it stays an explicit fatal rather than a silently constructed instance.
fn eval_native_user_constant_element<V: RuntimeValueOps>(
    value: &NativeCallableDefault,
    values: &mut V,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match value {
        NativeCallableDefault::ExecutablePath => Err(EvalStatus::RuntimeFatal),
        NativeCallableDefault::Null => values.null(),
        NativeCallableDefault::Bool(value) => values.bool_value(*value),
        NativeCallableDefault::Int(value) => values.int(*value),
        NativeCallableDefault::Float(value) => values.float(*value),
        NativeCallableDefault::String(value) => values.string(value),
        NativeCallableDefault::Bytes(value) => values.string_bytes_value(value),
        NativeCallableDefault::EmptyArray => values.array_new(0),
        NativeCallableDefault::Array(elements) => {
            materialize_native_callable_array_default_elements(
                elements,
                values,
                eval_native_user_constant_element::<V>,
            )
        }
        NativeCallableDefault::Object { .. } | NativeCallableDefault::DeferredError(_)
        | NativeCallableDefault::Expression { .. } => Err(EvalStatus::RuntimeFatal),
    }
}

/// Materializes one eval-visible predefined constant into a runtime cell.
pub(in crate::interpreter) fn eval_predefined_constant(
    name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(value) = eval_predefined_constant_value(name) else {
        return Ok(None);
    };
    match value {
        EvalPredefinedConstant::Null => values.null().map(Some),
        EvalPredefinedConstant::Bool(value) => values.bool_value(value).map(Some),
        EvalPredefinedConstant::Int(value) => values.int(value).map(Some),
        EvalPredefinedConstant::Float(value) => values.float(value).map(Some),
        EvalPredefinedConstant::String(value) => values.string(value).map(Some),
    }
}

/// Returns eval-visible predefined constants that do not live in dynamic context.
pub(in crate::interpreter) fn eval_predefined_constant_value(
    name: &str,
) -> Option<EvalPredefinedConstant> {
    let name = name.trim_start_matches('\\');
    if let Some(value) = elephc_pcntl::host_pcntl_int_constant(name) {
        return Some(EvalPredefinedConstant::Int(value));
    }
    // The tokenizer ids are asked before the catalog for the same reason the PCNTL table is:
    // neither has a single catalogued value. PCNTL's depend on the TARGET's libc, and `T_*`
    // depend on the emulated PHP PROFILE — every id shifts between releases and `T_PIPE` does
    // not exist before 8.4 — so `ConstValue` cannot express them and `eval_php_profile` owns
    // the answer for the profile this bridge is emulating.
    if let Some(value) = crate::eval_php_profile::eval_token_id(name) {
        return Some(EvalPredefinedConstant::Int(value));
    }
    if let Some(value) = eval_target_dependent_constant(name) {
        return Some(value);
    }
    let constant = elephc_builtin_contract::lookup_constant(name)?;
    if !matches!(
        elephc_builtin_contract::eval_constant_support(constant),
        elephc_builtin_contract::BackendSupport::Implemented(elephc_builtin_contract::BackendImplementation::Interpreter)
    ) || !eval_constant_defined_on_host(constant)
    {
        return None;
    }
    match constant.value {
        ConstValue::Int(value) => Some(EvalPredefinedConstant::Int(value)),
        ConstValue::Float(value) => Some(EvalPredefinedConstant::Float(value)),
        ConstValue::Str(value) => Some(EvalPredefinedConstant::String(value)),
        // `ZEND_THREAD_SAFE` / `ZEND_DEBUG_BUILD`: catalogued booleans on the predefined route.
        ConstValue::Bool(value) => Some(EvalPredefinedConstant::Bool(value)),
        ConstValue::Null => Some(EvalPredefinedConstant::Null),
        // Standalone eval has no stream-resource provider; native programs register theirs.
        ConstValue::StreamResource(_) => None,
        // A target-dependent name without an arm above is a catalog/interpreter mismatch,
        // which `every_catalogued_constant_has_its_declared_eval_route` reports.
        ConstValue::TargetDependent(_) => None,
    }
}

/// Returns whether php defines `constant` on the platform this interpreter was built for.
///
/// The catalog restricts a few names to the platforms whose php has them and spells each target
/// `<os>-<arch>` (`PHP_WINDOWS_VERSION_*` is `windows-x86_64` only). The interpreter is linked
/// into the program it serves, so its own `target_os` is the program's OS; elsewhere the name is
/// undefined, as the compiled side answers.
pub(in crate::interpreter) fn eval_constant_defined_on_host(
    constant: &elephc_builtin_contract::ConstantContract,
) -> bool {
    let os = if cfg!(target_os = "windows") {
        "windows-"
    } else if cfg!(target_os = "linux") {
        "linux-"
    } else if cfg!(target_os = "ios") {
        "ios-"
    } else {
        "macos-"
    };
    constant
        .target_support
        .is_none_or(|targets| targets.iter().any(|target| target.starts_with(os)))
}

/// Values the catalog marks `TargetDependent`: Magician computes them for the target it is
/// linked into and the PHP profile it emulates, under the catalogued name.
fn eval_target_dependent_constant(name: &str) -> Option<EvalPredefinedConstant> {
    let is_macos = cfg!(target_vendor = "apple");
    if let Some(value) = elephc_builtin_contract::core_environment_constant(name, is_macos) {
        return Some(match value {
            ConstValue::Str(value) => EvalPredefinedConstant::String(value),
            ConstValue::Int(value) => EvalPredefinedConstant::Int(value),
            ConstValue::Bool(value) => EvalPredefinedConstant::Bool(value),
            _ => unreachable!("Core environment metadata contains only strings, integers, and booleans"),
        });
    }
    Some(match name {
        "PHP_BINARY" => {
            static BINARY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            EvalPredefinedConstant::String(BINARY.get_or_init(|| {
                std::env::current_exe().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
            }))
        }
        "ICONV_IMPL" => EvalPredefinedConstant::String(elephc_iconv::implementation_name(is_macos)),
        "ICONV_VERSION" => EvalPredefinedConstant::String(elephc_iconv::ICONV_VERSION),
        "PHP_OS" => EvalPredefinedConstant::String(eval_php_os_name()),
        "PHP_OS_FAMILY" => EvalPredefinedConstant::String(eval_php_os_family_name()),
        "PHP_VERSION" => EvalPredefinedConstant::String(
            crate::eval_php_profile::eval_php_version_string(),
        ),
        "PHP_VERSION_ID" => EvalPredefinedConstant::Int(i64::from(
            crate::eval_php_profile::eval_php_reported_version_id(),
        )),
        "PHP_MAJOR_VERSION" => EvalPredefinedConstant::Int(EVAL_PHP_MAJOR_VERSION),
        "PHP_MINOR_VERSION" => EvalPredefinedConstant::Int(
            crate::eval_php_profile::eval_php_minor_version(),
        ),
        "PHP_RELEASE_VERSION" => {
            EvalPredefinedConstant::Int(crate::eval_php_profile::eval_php_release_version())
        }
        "PHP_EXTRA_VERSION" => EvalPredefinedConstant::String(EVAL_PHP_EXTRA_VERSION),
        "PHP_SAPI" => EvalPredefinedConstant::String(crate::eval_php_profile::eval_php_sapi()),
        "E_ALL" => EvalPredefinedConstant::Int(crate::eval_php_profile::eval_all_error_mask()),
        "DIRECTORY_SEPARATOR" => EvalPredefinedConstant::String("/"),
        "PATH_SEPARATOR" => EvalPredefinedConstant::String(":"),
        // The platform's `MAXPATHLEN`, as the compiled prescan answers it (1024 on macOS, 4096 on
        // Linux). It had no arm, so Laravel's `FileViewFinder::findInPaths()` fataled on it.
        "PHP_MAXPATHLEN" => EvalPredefinedConstant::Int(if is_macos { 1024 } else { 4096 }),
        // The libc's `AF_INET6`, as the compiled prescan answers it (30 on Darwin, 10 on Linux).
        "STREAM_PF_INET6" => EvalPredefinedConstant::Int(if is_macos { 30 } else { 10 }),
        // Platform `fnmatch(3)` flag values; the fnmatch/glob builtins interpret the same bits.
        "CHAR_MAX" => EvalPredefinedConstant::Int(i64::from(libc::c_char::MAX)),
        "MSG_EAGAIN" => EvalPredefinedConstant::Int(i64::from(libc::EAGAIN)),
        "MSG_ENOMSG" => EvalPredefinedConstant::Int(i64::from(libc::ENOMSG)),
        "FNM_NOESCAPE" => EvalPredefinedConstant::Int(EVAL_FNM_NOESCAPE),
        "FNM_PATHNAME" => EvalPredefinedConstant::Int(EVAL_FNM_PATHNAME),
        "CODESET" => EvalPredefinedConstant::Int(if is_macos { 0 } else { 14 }),
        "LC_ALL" => EvalPredefinedConstant::Int(if is_macos { 0 } else { 6 }),
        "LC_COLLATE" => EvalPredefinedConstant::Int(if is_macos { 1 } else { 3 }),
        "LC_CTYPE" => EvalPredefinedConstant::Int(if is_macos { 2 } else { 0 }),
        "LC_MESSAGES" => EvalPredefinedConstant::Int(if is_macos { 6 } else { 5 }),
        "LC_MONETARY" => EvalPredefinedConstant::Int(if is_macos { 3 } else { 4 }),
        "LC_NUMERIC" => EvalPredefinedConstant::Int(if is_macos { 4 } else { 1 }),
        "LC_TIME" => EvalPredefinedConstant::Int(if is_macos { 5 } else { 2 }),
        _ => return None,
    })
}

/// Returns the PHP_OS spelling for the host platform running the eval interpreter.
fn eval_php_os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Darwin"
    } else {
        "Linux"
    }
}

/// Returns the PHP OS-family constant for the host platform running the eval bridge.
fn eval_php_os_family_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Darwin"
    } else {
        "Linux"
    }
}

/// Resolves one eval magic constant against fragment and dynamic-call metadata.
pub(super) fn eval_magic_const(
    magic: &EvalMagicConst,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match magic {
        EvalMagicConst::File => values.string(&context.eval_file_magic()),
        EvalMagicConst::Dir => values.string(context.call_dir()),
        EvalMagicConst::Line(line) => values.int(*line),
        EvalMagicConst::Function => values.string(&generic_source_symbol(
            context
                .current_magic_function()
                .or_else(|| context.current_function())
                .unwrap_or(""),
        )),
        EvalMagicConst::Method => values.string(&generic_source_symbol(
            context
                .current_magic_method()
                .or_else(|| context.current_function())
                .unwrap_or(""),
        )),
        EvalMagicConst::Class => values.string(&generic_source_symbol(context.current_magic_class().unwrap_or(""))),
        EvalMagicConst::Namespace => values.string(""),
        EvalMagicConst::Trait => values.string(&generic_source_symbol(context.current_magic_trait().unwrap_or(""))),
    }
}

#[cfg(test)]
mod curl_constant_fallback_tests {
    use super::*;

    /// `CURLOPT_URL`/`CURLOPT_RETURNTRANSFER` resolve through the same predefined-constant
    /// path `JSON_PRETTY_PRINT` etc. use, table-driven through the shared constant catalog
    /// (`elephc_builtin_contract` `catalog_constants_curl`) rather than a 689-arm hand-written
    /// match — this is a pure-data lookup, so it needs no bridge, no feature flag, and no
    /// linked libcurl to verify (the catalog publishes curl constants unconditionally).
    #[test]
    fn curl_constants_resolve_through_the_predefined_constant_fallback() {
        assert!(matches!(
            eval_predefined_constant_value("CURLOPT_URL"),
            Some(EvalPredefinedConstant::Int(10002))
        ));
        assert!(matches!(
            eval_predefined_constant_value("CURLOPT_RETURNTRANSFER"),
            Some(EvalPredefinedConstant::Int(19913))
        ));
        assert!(matches!(
            eval_predefined_constant_value("CURLE_OK"),
            Some(EvalPredefinedConstant::Int(0))
        ));
    }

    /// A name that merely LOOKS curl-ish must not resolve — the fallback is a whole-name
    /// table lookup, not a prefix match, matching every other predefined-constant arm in
    /// this file.
    #[test]
    fn a_curl_shaped_unknown_name_does_not_resolve() {
        assert!(eval_predefined_constant_value("CURLOPT_NOT_A_REAL_OPTION").is_none());
    }

    /// Verifies Magician resolves exactly the constants whose catalog eval route says it
    /// does: every `Implemented` one has a value, every `Unsupported` one has none, and a name
    /// the catalog restricts to other platforms has none here.
    #[test]
    fn every_catalogued_constant_has_its_declared_eval_route() {
        use elephc_builtin_contract::{constants, eval_constant_support, BackendSupport};
        for constant in constants() {
            let resolved = eval_predefined_constant_value(constant.name).is_some();
            if !eval_constant_defined_on_host(constant) {
                assert!(!resolved, "{} resolves off its catalogued targets", constant.name);
                continue;
            }
            match eval_constant_support(constant) {
                BackendSupport::Implemented(elephc_builtin_contract::BackendImplementation::Prelude) => {
                    assert!(!resolved, "{} requires registration by the host", constant.name);
                }
                BackendSupport::Implemented(_) => assert!(
                    resolved,
                    "{} is eval-supported per the catalog but does not resolve",
                    constant.name
                ),
                BackendSupport::Unsupported(reason) => assert!(
                    !resolved,
                    "{} resolves in eval but the catalog says {reason:?}",
                    constant.name
                ),
            }
        }
    }

    /// The global `DATE_*` masks resolve to the same strings as `DateTimeInterface`, including
    /// the escaped `T` in `DATE_ATOM` and the literal `GMT` in `DATE_RFC7231`. Lookup stays
    /// case-sensitive.
    #[test]
    fn date_format_constants_resolve_to_php_format_strings() {
        assert!(matches!(
            eval_predefined_constant_value("DATE_ATOM"),
            Some(EvalPredefinedConstant::String("Y-m-d\\TH:i:sP"))
        ));
        assert!(matches!(
            eval_predefined_constant_value("DATE_RFC7231"),
            Some(EvalPredefinedConstant::String("D, d M Y H:i:s \\G\\M\\T"))
        ));
        assert!(matches!(
            eval_predefined_constant_value("DATE_ISO8601_EXPANDED"),
            Some(EvalPredefinedConstant::String("X-m-d\\TH:i:sP"))
        ));
        assert!(eval_predefined_constant_value("date_atom").is_none());
    }

    /// The existing (pre-curl) predefined constants must still resolve unchanged: the new
    /// fallback arm must not have shadowed or reordered anything above it in the match.
    #[test]
    fn pre_existing_predefined_constants_still_resolve() {
        assert!(matches!(
            eval_predefined_constant_value("JSON_PRETTY_PRINT"),
            Some(EvalPredefinedConstant::Int(_))
        ));
        assert!(matches!(
            eval_predefined_constant_value("PHP_INT_MAX"),
            Some(EvalPredefinedConstant::Int(i64::MAX))
        ));
    }
}

/// Removes specialization arguments from PHP magic constants while preserving namespace spelling.
fn generic_source_symbol(name: &str) -> String {
    let mut depth = 0usize;
    name.chars().filter(|ch| {
        match ch {
            '<' => { depth += 1; false }
            '>' if depth > 0 => { depth -= 1; false }
            _ => depth == 0,
        }
    }).collect()
}

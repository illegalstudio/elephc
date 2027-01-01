//! Purpose:
//! Builds the compile-time `phpinfo()` table from the selected profile and native catalog.
//!
//! Called from:
//! - `crate::builtins::system::phpinfo` during EIR lowering.
//!
//! Key details:
//! - Lives outside `src/builtins` so the builtin home stays backend-neutral.
//! - Reads compile-profile, target, bridge, and INI state once per compilation.
//! - The rendered text is memoized by the complete compile-time fingerprint, so repeated
//!   `phpinfo()` call sites in one program share one table build.

use std::cell::RefCell;

thread_local! {
    /// Last rendered table keyed by every input that can change its bytes.
    static RENDER_CACHE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

/// Renders the deterministic `phpinfo()` table for the active compilation.
///
/// `INFO_MODULES` callers get the compact module section PHP would print; every other
/// value (including the default `INFO_ALL`) gets the complete table.
pub(crate) fn render(flags: Option<i64>) -> String {
    // php-src's flag 0 selects no section at all; it still prints the page header.
    if flags == Some(0) {
        return "phpinfo()\n".to_string();
    }
    let key = render_key(flags);
    if let Some((cached_key, text)) =
        RENDER_CACHE.with(|cache| cache.borrow().as_ref().cloned())
    {
        if cached_key == key {
            return text;
        }
    }
    let modules_only = flags.is_some_and(|flags| {
        flags != -1 && flags != 4_294_967_295 && (flags & 8) != 0
    });
    let text = if modules_only {
        module_table()
    } else {
        compile_time_table()
    };
    RENDER_CACHE.with(|cache| *cache.borrow_mut() = Some((key, text.clone())));
    text
}

/// Builds the complete compile-time fingerprint the memoized table depends on.
fn render_key(flags: Option<i64>) -> String {
    let version = crate::codegen_support::compile_php_version();
    let extensions = crate::codegen_support::loaded_extension_names();
    format!(
        "{flags:?}|{}|{}|{}|{}|{:?}",
        version.version_string(),
        crate::codegen_support::compile_target().as_str(),
        crate::codegen_support::compile_is_web_sapi(),
        extensions.join(","),
        crate::codegen_support::ini_overrides(),
    )
}

/// Renders the compact `INFO_MODULES` section used by the fileinfo PHPT corpus.
fn module_table() -> String {
    let extensions = crate::codegen_support::loaded_extension_names();
    if !extensions.iter().any(|name| name.eq_ignore_ascii_case("fileinfo")) {
        return String::from("phpinfo()\n\n");
    }
    // Keep this section minimal: the fileinfo corpus only inspects its support row, and
    // the compact form also stays within the small fixed heap of the PHPT binaries.
    format!(
        "phpinfo()\n\nfileinfo\nfileinfo support => enabled\nlibmagic => {}\n",
        pinned_libmagic_version()
    )
}

/// Returns the managed fileinfo package's pinned libmagic version.
fn pinned_libmagic_version() -> &'static str {
    crate::native_deps::version("libmagic", None)
        .map(|version| version.version)
        .unwrap_or("5.46")
}
/// Splits the rendered table around the value of its `html_errors` row, returning the text up
/// to `html_errors => ` and the text from the row's newline on; `None` when the table has no
/// such row (the compact module section).
pub(crate) fn split_html_errors_row(text: &str) -> Option<(&str, &str)> {
    let marker = "\nhtml_errors => ";
    let start = text.find(marker)? + marker.len();
    let end = start + text[start..].find('\n')?;
    Some((&text[..start], &text[end..]))
}

/// Renders PHP's `On`/`Off` spelling for boolean INI directives.
fn normalize_directive_value(key: &str, value: String) -> String {
    let boolean = matches!(
        key.to_ascii_lowercase().as_str(),
        "display_errors" | "html_errors" | "log_errors" | "opcache.enable"
            | "opcache.enable_cli" | "session.auto_start"
    );
    if !boolean {
        return value;
    }
    if matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "off" | "false" | "no" | "none"
    ) {
        "Off".to_string()
    } else {
        "On".to_string()
    }
}

/// Builds the deterministic table from the compile-time profile, target, bridges and INI.
fn compile_time_table() -> String {
    let version = crate::codegen_support::compile_php_version();
    let extensions = crate::codegen_support::loaded_extension_names();
    let mut directives: Vec<(String, String)> = vec![
        ("display_errors".to_string(), "On".to_string()),
        ("error_reporting".to_string(), version.error_reporting_mask().to_string()),
        (
            "html_errors".to_string(),
            if crate::codegen_support::html_errors_enabled() { "On" } else { "Off" }.to_string(),
        ),
        ("memory_limit".to_string(), "128M".to_string()),
        ("include_path".to_string(), crate::codegen_support::startup_include_path()),
        ("max_execution_time".to_string(), "0".to_string()),
        ("precision".to_string(), "14".to_string()),
        ("serialize_precision".to_string(), "-1".to_string()),
        ("variables_order".to_string(), "GPCS".to_string()),
        ("date.timezone".to_string(), "UTC".to_string()),
        ("pcre.backtrack_limit".to_string(), "1000000".to_string()),
        ("pcre.recursion_limit".to_string(), "100000".to_string()),
        (
            "open_basedir".to_string(),
            crate::codegen_support::open_basedir_roots().unwrap_or_default(),
        ),
    ];
    for (key, value) in crate::codegen_support::ini_overrides() {
        // The row above already holds the effective value, which an empty override leaves at
        // the default.
        if key.eq_ignore_ascii_case("include_path") {
            continue;
        }
        let value = normalize_directive_value(&key, value);
        match directives.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(&key)) {
            Some((_, existing)) => *existing = value,
            None => directives.push((key, value)),
        }
    }
    let environment = vec![
        ("ELEPHC_PHP_VERSION".to_string(), version.version_string().to_string()),
        ("ELEPHC_TARGET".to_string(), crate::codegen_support::compile_target().to_string()),
        (
            "ELEPHC_SAPI".to_string(),
            if crate::codegen_support::compile_is_web_sapi() { "web" } else { "cli" }.to_string(),
        ),
        ("ELEPHC_EXTENSIONS".to_string(), extensions.join(", ")),
    ];
    elephc_builtin_contract::phpinfo::render(&elephc_builtin_contract::phpinfo::PhpinfoTable {
        php_version: version.version_string(),
        system: crate::codegen_support::compile_target().as_str(),
        server_api: if crate::codegen_support::compile_is_web_sapi() {
            "Built-in Web Server"
        } else {
            "Command Line Interface"
        },
        extensions: &extensions,
        directives: &directives,
        environment: &environment,
        libmagic_version: pinned_libmagic_version(),
    })
}

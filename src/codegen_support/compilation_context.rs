//! Purpose:
//! Stores per-thread compile profile, autoload metadata, and linked extension state.
//!
//! Called from:
//! - "crate::pipeline" before lowering and code generation.
//!
//! Key details:
//! - Thread-local storage isolates parallel compiler tests while keeping deep lowering APIs narrow.

use std::cell::{Cell, RefCell};

thread_local! {
    /// Number of `spl_autoload_register` closure rules extracted before code generation.
    static AUTOLOAD_RULE_COUNT: Cell<usize> = const { Cell::new(0) };
    /// Canonical PHP extension names supplied by linked bridge static libraries.
    static LINKED_EXTENSIONS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Selected PHP language profile and whether the current compilation uses web SAPI.
    static COMPILE_PROFILE: Cell<(crate::web_prelude::PhpVersion, bool)> =
        const { Cell::new((crate::web_prelude::PhpVersion::Php85, false)) };
    /// The compile-time `--ini KEY=VALUE` directive overrides of this compilation.
    static INI_OVERRIDES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// Whether `opcache.restrict_api` denies this binary's calls into the OPcache API.
    static OPCACHE_API_RESTRICTED: Cell<bool> = const { Cell::new(false) };
    /// How many scripts the compile-time OPcache manifest holds.
    static OPCACHE_MANIFEST_LEN: Cell<usize> = const { Cell::new(0) };
    /// Whether this program declares the Throwable `$message` slot as a boxed `mixed`.
    static THROWABLE_MESSAGE_BOXED: Cell<bool> = const { Cell::new(false) };
}

/// Records whether the checker widened the Throwable `$message` slot to a boxed `mixed`
/// (`program_stores_non_string_throwable_message`). Decided once per program by the checker; every
/// native producer and reader of the message words reads it through
/// `throwable_layout::message_slot_is_boxed`.
pub fn set_throwable_message_boxed(boxed: bool) {
    THROWABLE_MESSAGE_BOXED.with(|cell| cell.set(boxed));
}

/// Whether this compilation's Throwable `$message` slot is a boxed `mixed`.
pub(crate) fn throwable_message_boxed() -> bool {
    THROWABLE_MESSAGE_BOXED.with(Cell::get)
}

/// Records how many scripts this binary's compile-time OPcache manifest holds.
///
/// They occupy hash slots in php-src like any cached script — the entry script and every static
/// `require` are compiled into the cache before a dynamic include runs — so the runtime tier's
/// capacity is the prime MINUS these. Read via [`opcache_manifest_len`].
pub fn set_opcache_manifest_len(len: usize) {
    OPCACHE_MANIFEST_LEN.with(|cell| cell.set(len));
}

/// How many scripts this compilation's OPcache manifest holds.
pub(crate) fn opcache_manifest_len() -> usize {
    OPCACHE_MANIFEST_LEN.with(Cell::get)
}

/// Records whether `opcache.restrict_api` denies this binary's OPcache API calls.
///
/// Decided ONCE, in the pipeline, by `opcache_prelude::restrict_api_denies` — the same verdict
/// the injected native bodies bake. Carried here because the eval bridge needs it too: an
/// OPcache call the compiler cannot see (a runtime-provided `eval()` source) never gets a
/// native body, and the interpreter's own handler must refuse it just the same. Read via
/// [`opcache_api_restricted`].
pub fn set_opcache_api_restricted(restricted: bool) {
    OPCACHE_API_RESTRICTED.with(|cell| cell.set(restricted));
}

/// Whether `opcache.restrict_api` denies this compilation's OPcache API calls.
pub(crate) fn opcache_api_restricted() -> bool {
    OPCACHE_API_RESTRICTED.with(Cell::get)
}

/// Records the PHP language profile and SAPI mode of the current compilation.
///
/// Called once from `pipeline::compile` before any prelude runs, so every later
/// phase (prescan constants, EIR lowering, per-instruction lowering) observes the
/// same pair. Read via [`compile_php_version`] / [`compile_is_web_sapi`].
pub fn set_compile_profile(php_version: crate::web_prelude::PhpVersion, web: bool) {
    COMPILE_PROFILE.with(|profile| profile.set((php_version, web)));
}

/// Returns the PHP language profile this compilation targets (default: the newest
/// maintained profile, matching `--php-version`'s own default).
pub(crate) fn compile_php_version() -> crate::web_prelude::PhpVersion {
    COMPILE_PROFILE.with(|profile| profile.get().0)
}

/// Returns whether this compilation is a `--web` build (default: `false`, i.e. CLI).
pub(crate) fn compile_is_web_sapi() -> bool {
    COMPILE_PROFILE.with(|profile| profile.get().1)
}

/// Sets the number of autoload rules registered.
pub fn set_autoload_rule_count(n: usize) {
    AUTOLOAD_RULE_COUNT.with(|c| c.set(n));
}

/// Returns the number of autoload rules registered.
pub fn autoload_rule_count() -> usize {
    AUTOLOAD_RULE_COUNT.with(|c| c.get())
}

/// Records the canonical PHP extension names of the bridge staticlibs linked
/// into the current compilation, so `extension_loaded()` / `get_loaded_extensions()`
/// report them in addition to the always-present core set. Set from the pipeline
/// before codegen; read via [`linked_extensions`]. Passing an empty vec (the
/// default) reports only the core extensions, matching a bridge-free program.
pub fn set_linked_extensions(extensions: Vec<String>) {
    LINKED_EXTENSIONS.with(|names| *names.borrow_mut() = extensions);
}

/// Returns the canonical PHP extension names of the bridges linked into the
/// current compilation (empty unless [`set_linked_extensions`] ran for it).
pub(crate) fn linked_extensions() -> Vec<String> {
    LINKED_EXTENSIONS.with(|names| names.borrow().clone())
}

/// Records this compilation's `--ini` directive overrides.
///
/// Set from the pipeline alongside the compile profile, because the values are
/// consumed far below the parameter list that carries them — the OPcache runtime
/// cache configuration is baked in per-instruction lowering. Read via
/// [`ini_overrides`].
pub fn set_ini_overrides(overrides: Vec<(String, String)>) {
    INI_OVERRIDES.with(|entries| *entries.borrow_mut() = overrides);
}

/// Parses a `display_errors` value like php-src's `php_get_display_errors_mode`: 0 off, 1 stdout,
/// 2 stderr. `on`/`yes`/`true`/`stdout` are 1, `stderr` is 2, anything else is its leading
/// integer, and any non-zero integer other than 2 is stdout.
pub fn display_errors_mode(value: &str) -> u8 {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "on" | "yes" | "true" | "stdout" => return 1,
        "stderr" => return 2,
        _ => {}
    }
    let text = value.trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, text.strip_prefix('+').unwrap_or(text)),
    };
    let number = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |acc, byte| acc.saturating_mul(10).saturating_add(i64::from(byte - b'0')));
    match sign * number {
        0 => 0,
        2 => 2,
        _ => 1,
    }
}

/// The `display_errors` mode this compilation bakes in through `--ini display_errors=...`, in
/// php's numbering, or `None` when the program keeps php CLI's default (stdout).
pub fn startup_display_errors() -> Option<u8> {
    ini_overrides()
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("display_errors"))
        .map(|(_, value)| display_errors_mode(value))
}

/// Interprets a PHP INI boolean value with `zend_ini_parse_bool`'s spellings and fallback.
///
/// Both the compiler pipeline and the codegen test harness read `--ini` overrides through this
/// function, so a fixture cannot silently exercise a different `tidy.clean_output` value than
/// the CLI would.
pub fn ini_bool(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "true" | "yes" | "on" => true,
        "false" | "no" | "off" | "none" => false,
        _ => {
            // php-src falls back to `strtol(value, NULL, 10) != 0`: leading
            // whitespace and a sign are accepted, and parsing stops at the
            // first non-digit. An overflowing quantity is still nonzero.
            let trimmed = lower.trim_start();
            let bytes = trimmed.as_bytes();
            let mut index = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
            let digit_start = index;
            while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                index += 1;
            }
            if index == digit_start {
                return false;
            }
            trimmed[..index]
                .parse::<i128>()
                .map_or(true, |quantity| quantity != 0)
        }
    }
}

/// Returns this compilation's `--ini` directive overrides (empty unless
/// [`set_ini_overrides`] ran for it, which is the no-override default).
pub fn ini_overrides() -> Vec<(String, String)> {
    INI_OVERRIDES.with(|entries| entries.borrow().clone())
}

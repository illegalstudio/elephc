//! Purpose:
//! Stores per-thread compile profile, autoload metadata, and linked extension and stream
//! reader state.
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
    /// Which stream readers and bridges the current compilation links: the phar bridge, zlib,
    /// bz2, and the tokenizer and crypto bridges.
    static LINKED_STREAM_READERS: Cell<LinkedStreamReaders> =
        const { Cell::new(LinkedStreamReaders { phar: false, zlib: false, bz2: false, tokenizer: false, crypto: false }) };
    /// Selected PHP language profile and whether the current compilation uses web SAPI.
    static COMPILE_PROFILE: Cell<(crate::web_prelude::PhpVersion, bool)> =
        const { Cell::new((crate::web_prelude::PhpVersion::Php85, false)) };
    /// Output target selected for the current compilation (host when unset).
    static COMPILE_TARGET: Cell<Option<crate::codegen_support::platform::Target>> =
        const { Cell::new(None) };
    /// The compile-time `--ini KEY=VALUE` directive overrides of this compilation.
    static INI_OVERRIDES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// Whether `opcache.restrict_api` denies this binary's calls into the OPcache API.
    static OPCACHE_API_RESTRICTED: Cell<bool> = const { Cell::new(false) };
    /// How many scripts the compile-time OPcache manifest holds.
    static OPCACHE_MANIFEST_LEN: Cell<usize> = const { Cell::new(0) };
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

/// Resolves php's compiled `display_errors` mode from the `--ini` overrides.
///
/// php applies the last assignment to a directive, so the last one wins. Without an
/// override the CLI default is `1`: the display copy renders through the output layer.
/// `0` disables it and `2` (`stderr`) renders it on the diagnostic stream.
pub fn display_errors_mode() -> u8 {
    ini_overrides()
        .iter()
        .rev()
        .find(|(name, _)| name == "display_errors")
        .map(|(_, value)| {
            elephc_builtin_contract::mbstring_abi::ini::core::display_errors_mode(value.as_bytes())
        })
        .unwrap_or(1)
}

/// Records the output target of the current compilation.
pub fn set_compile_target(target: crate::codegen_support::platform::Target) {
    COMPILE_TARGET.with(|slot| slot.set(Some(target)));
}

/// Returns the selected output target, defaulting to the host for direct codegen tests.
pub(crate) fn compile_target() -> crate::codegen_support::platform::Target {
    COMPILE_TARGET
        .with(Cell::get)
        .unwrap_or_else(crate::codegen_support::platform::Target::detect_host)
}

/// Extensions every AOT elephc binary reports as loaded, matching `extension_loaded()`.
///
/// `fileinfo` is listed even when the program never references it: the compiler ships the
/// extension surface and links the managed bridge on first use. The eval interpreter keeps its
/// own list and does not provide fileinfo.
pub(crate) const CORE_LOADED_EXTENSIONS: &[&str] = &[
    "Core",
    "standard",
    "SPL",
    "json",
    "pcre",
    "date",
    "ctype",
    "mbstring",
    "random",
    "Reflection",
    "Zend OPcache",
    "fileinfo",
];

/// Returns the effective extension set: core modules plus the bridges linked into this build.
pub(crate) fn loaded_extension_names() -> Vec<String> {
    let mut names: Vec<String> = CORE_LOADED_EXTENSIONS
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    for extension in linked_extensions() {
        if !names
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&extension))
        {
            names.push(extension);
        }
    }
    names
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

/// The stream readers a compilation links, whose entry points a site that reads a name known
/// only at run time publishes into their runtime slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkedStreamReaders {
    /// The `elephc_phar` bridge, behind `phar://` reads and their `url_stat`.
    pub phar: bool,
    /// libz, behind `compress.zlib://` and `zlib.inflate`.
    pub zlib: bool,
    /// libbz2, behind `compress.bzip2://` and `bzip2.decompress`.
    pub bz2: bool,
    /// The `elephc_tokenizer` bridge, whose highlight scan `highlight_string()`,
    /// `highlight_file()`, `show_source()` and `php_strip_whitespace()` read.
    pub tokenizer: bool,
    /// The `elephc_crypto` bridge, on its own or embedded in Magician, whose
    /// `elephc_crypto_crypt` `crypt()` calls.
    pub crypto: bool,
}

/// Records the stream readers the current compilation links. The pipeline seeds it before
/// codegen; a dynamic callable wrapper lowers a stream builtin whether or not the program
/// links its readers, so its publication must name only the linked ones.
pub fn set_linked_stream_readers(readers: LinkedStreamReaders) {
    LINKED_STREAM_READERS.with(|slot| slot.set(readers));
}

/// Returns the stream readers the current compilation links (none unless
/// [`set_linked_stream_readers`] ran for it).
pub(crate) fn linked_stream_readers() -> LinkedStreamReaders {
    LINKED_STREAM_READERS.with(Cell::get)
}

/// Parses a PHP `memory_limit` quantity into bytes.
///
/// `-1` and `0` mean no lower limit (php-src refuses zero while memory is already in use and
/// keeps the previous value); `K`, `M`, and `G` use PHP's 1024-based multipliers.
#[cfg(test)]
pub fn parse_memory_limit_bytes(value: &str) -> Result<Option<usize>, String> {
    let trimmed = value.trim();
    if trimmed == "-1" || trimmed == "0" {
        return Ok(None);
    }
    let (digits, multiplier) = match trimmed.as_bytes().last() {
        Some(b'K' | b'k') => (&trimmed[..trimmed.len() - 1], 1024u64),
        Some(b'M' | b'm') => (&trimmed[..trimmed.len() - 1], 1024u64 * 1024),
        Some(b'G' | b'g') => (&trimmed[..trimmed.len() - 1], 1024u64 * 1024 * 1024),
        _ => (trimmed, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("invalid memory_limit value `{value}`"));
    }
    let number = digits
        .parse::<u64>()
        .map_err(|_| format!("invalid memory_limit value `{value}`"))?;
    let bytes = number
        .checked_mul(multiplier)
        .ok_or_else(|| format!("memory_limit value `{value}` overflows"))?;
    usize::try_from(bytes)
        .map(Some)
        .map_err(|_| format!("memory_limit value `{value}` overflows"))
}

/// Returns whether a positive PHP quantity exceeds `u64::MAX` before the signed mirror wraps it.
fn unsigned_quantity_overflows_u64(value: &str) -> bool {
    let bytes = value.trim().as_bytes();
    let mut cursor = 0;
    if bytes.get(cursor).is_some_and(|byte| matches!(byte, b'+' | b'-')) {
        cursor += 1;
    }
    if cursor >= bytes.len() {
        return false;
    }
    let radix = if bytes[cursor] == b'0' && cursor + 1 < bytes.len() {
        match bytes[cursor + 1] | 0x20 {
            b'x' => 16,
            b'b' => 2,
            _ => 8,
        }
    } else if bytes[cursor] == b'0' {
        8
    } else {
        10
    };
    if matches!(radix, 16 | 2) && cursor + 1 < bytes.len() {
        cursor += 2;
    }
    let digit = |byte: u8, radix: u32| -> Option<u32> {
        match (radix, byte) {
            (16, byte @ b'0'..=b'9') => Some(u32::from(byte - b'0')),
            (16, byte @ b'a'..=b'f') => Some(u32::from(byte - b'a' + 10)),
            (16, byte @ b'A'..=b'F') => Some(u32::from(byte - b'A' + 10)),
            (8, byte @ b'0'..=b'7') => Some(u32::from(byte - b'0')),
            (2, b'0'..=b'1') => Some(u32::from(byte - b'0')),
            (10, byte @ b'0'..=b'9') => Some(u32::from(byte - b'0')),
            _ => None,
        }
    };
    let mut magnitude = 0_u128;
    let mut digits = 0_usize;
    while cursor < bytes.len() {
        let Some(value) = digit(bytes[cursor], radix) else {
            break;
        };
        magnitude = magnitude * u128::from(radix) + u128::from(value);
        if magnitude > u128::from(u64::MAX) {
            return true;
        }
        cursor += 1;
        digits += 1;
    }
    if digits == 0 {
        return false;
    }
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    let last = bytes[bytes.len() - 1] | 0x20;
    let multiplier = match last {
        b'k' => 1024_u128,
        b'm' => 1024 * 1024,
        b'g' => 1024 * 1024 * 1024,
        _ => return false,
    };
    magnitude
        .checked_mul(multiplier)
        .is_none_or(|scaled| scaled > u128::from(u64::MAX))
}

/// Returns the unsigned `memory_limit` byte result for a positive quantity, including a
/// `K`/`M`/`G` suffix applied modulo 2^64.
///
/// The signed `zend_ini_parse_quantity` mirror reports a positive magnitude at or above 2^63 as
/// a negative sentinel BEFORE applying the suffix. `memory_limit` uses the unsigned parser
/// instead, where the factor wraps: `9223372036854784000K` is `(2^63 + 8192) * 1024`, which is
/// 8 MiB modulo 2^64. Returns `None` for a negative, malformed, or base-overflowed value; those
/// keep the signed path's existing unlimited/refusal result.
fn unsigned_scaled_quantity(value: &str) -> Option<u64> {
    let bytes = value.trim().as_bytes();
    if bytes.first() == Some(&b'-') {
        return None;
    }
    let cursor = usize::from(bytes.first() == Some(&b'+'));
    if cursor >= bytes.len() {
        return None;
    }
    let (radix, mut cursor) = if bytes[cursor] == b'0' && cursor + 1 < bytes.len() {
        match bytes[cursor + 1] | 0x20 {
            b'x' => (16_u32, cursor + 2),
            b'b' => (2_u32, cursor + 2),
            _ => (8_u32, cursor),
        }
    } else if bytes[cursor] == b'0' {
        (8_u32, cursor)
    } else {
        (10_u32, cursor)
    };
    let digit = |byte: u8, radix: u32| -> Option<u32> {
        match (radix, byte) {
            (16, byte @ b'0'..=b'9') => Some(u32::from(byte - b'0')),
            (16, byte @ b'a'..=b'f') => Some(u32::from(byte - b'a' + 10)),
            (16, byte @ b'A'..=b'F') => Some(u32::from(byte - b'A' + 10)),
            (8, byte @ b'0'..=b'7') => Some(u32::from(byte - b'0')),
            (2, b'0'..=b'1') => Some(u32::from(byte - b'0')),
            (10, byte @ b'0'..=b'9') => Some(u32::from(byte - b'0')),
            _ => None,
        }
    };
    let mut magnitude: u128 = 0;
    let mut digits = 0_usize;
    while cursor < bytes.len() {
        let Some(value) = digit(bytes[cursor], radix) else {
            break;
        };
        magnitude = magnitude * u128::from(radix) + u128::from(value);
        if magnitude > u128::from(u64::MAX) {
            return None;
        }
        cursor += 1;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    // Only a spaced suffix (`12 M`) has bytes between the digits and the final multiplier
    // character; any other trailing data keeps the signed parser's warn-and-prefix result.
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    let factor = match bytes.last().copied().map(|byte| byte | 0x20) {
        Some(b'k') if cursor + 1 == bytes.len() => 1024_u64,
        Some(b'm') if cursor + 1 == bytes.len() => 1024 * 1024,
        Some(b'g') if cursor + 1 == bytes.len() => 1024 * 1024 * 1024,
        _ if cursor == bytes.len() => 1,
        _ => return None,
    };
    Some((magnitude as u64).wrapping_mul(factor))
}

/// Parses one startup `memory_limit` override with PHP's INI quantity rules.
///
/// `parse_ini_quantity` is the verified `zend_ini_parse_quantity` mirror used by the OPcache
/// directives; `memory_limit` accepts the same bases and suffixes (`0x800000`, `010`,
/// `0b1000`, `12 M`) and stores the parsed value even when it warns. The signed mirror
/// reports a positive value at or above `2^63` as a negative sentinel; startup treats that,
/// and any overflow result, as unlimited because the fixed arena already uses its capacity.
fn startup_memory_limit_quantity(value: &str) -> (Option<usize>, Option<String>) {
    let (parsed, mut diagnostic) = crate::opcache::directives::parse_ini_quantity(value);
    let negative = value.trim_start().starts_with('-');
    if negative && parsed > 0 {
        // The signed mirror wrapped a negative magnitude above 2^63 back into the positive
        // range. php-src's unsigned parser keeps that magnitude and treats the high result as
        // the full arena; install an 8 MiB ceiling only if the wrap is ignored.
        if diagnostic.is_none() {
            diagnostic = Some(format!(
                "Invalid quantity \"{value}\": value is out of range, using overflow result for backwards compatibility"
            ));
        }
        return (None, diagnostic);
    }
    if parsed == -1 {
        // `-1` is PHP's unlimited spelling; the signed mirror also lands here for a positive
        // quantity that wrapped to `u64::MAX`, which php-src accepts silently. Keep the
        // diagnostic for a genuinely negative overflow or a positive value beyond `u64::MAX`.
        return (
            None,
            if negative || unsigned_quantity_overflows_u64(value) {
                diagnostic
            } else {
                None
            },
        );
    }
    if parsed < 0 {
        if !negative {
            // A positive magnitude between 2^63 and u64::MAX wraps negative in the signed
            // mirror. The unsigned parser applies a suffix modulo 2^64, which can bring the
            // result back below 2^63 (`9223372036854784000K` is 8 MiB); only a value that
            // stays at or above 2^63 is the arena's unlimited spelling.
            if let Some(scaled) = unsigned_scaled_quantity(value) {
                if scaled < (1_u64 << 63) {
                    return (Some(scaled as usize), diagnostic);
                }
            }
            return (
                None,
                if unsigned_quantity_overflows_u64(value) {
                    diagnostic
                } else {
                    None
                },
            );
        }
        if parsed == i64::MIN {
            return (None, diagnostic);
        }
        if diagnostic.is_none() {
            diagnostic = Some(format!(
                "Invalid quantity \"{value}\": value is out of range, using overflow result for backwards compatibility"
            ));
        }
        return (Some(parsed.unsigned_abs() as usize), diagnostic);
    }
    (Some(parsed as usize), diagnostic)
}

/// Parses a startup `memory_limit` override, preserving PHP's zero-as-a-number rule.
///
/// Startup must distinguish unlimited (`-1`) from a finite zero that PHP refuses because its
/// 2 MiB startup allocation is already live. A malformed quantity follows php-src's
/// warn-and-store path instead of becoming a hard compile error.
pub fn parse_startup_memory_limit_bytes(value: &str) -> Result<Option<usize>, String> {
    let (bytes, diagnostic) = startup_memory_limit_quantity(value);
    if let Some(diagnostic) = diagnostic {
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Warning,
            format!("Warning: Invalid \"memory_limit\" setting. {diagnostic}"),
        );
    }
    Ok(bytes)
}

/// Returns the silent parsed value of one startup `memory_limit` override.
///
/// The floor and arena sizing run several times over the same merged override list, so they
/// must not emit php-src's quantity warning themselves; the CLI calls
/// [`parse_startup_memory_limit_bytes`] once when it reports the final override list.
pub(crate) fn startup_memory_limit_value(value: &str) -> Option<usize> {
    startup_memory_limit_quantity(value).0
}

/// Returns the `include_path` a compiled program starts with: the last `--ini` /
/// `elephc.toml` value, or `.` when none is configured or the last one is empty, which
/// php-src's `OnUpdateStringUnempty` refuses so the built-in default stays.
pub(crate) fn startup_include_path() -> String {
    ini_overrides()
        .into_iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("include_path"))
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| ".".to_string())
}

/// Returns the `max_execution_time` text a compiled program starts with: the last `--ini` /
/// `elephc.toml` value as given, or `0` (no limit), the php-cli default.
pub(crate) fn startup_max_execution_time() -> String {
    ini_overrides()
        .into_iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("max_execution_time"))
        .map(|(_, value)| value)
        .unwrap_or_else(|| "0".to_string())
}

/// Returns the `browscap` file a compiled program loads at startup, as php-src's browscap module
/// does in its MINIT: the last `--ini` / `elephc.toml` value through the INI scanner, up to a NUL
/// byte, or `None` when it is unset or empty. The name matches exactly, as php-src's directive
/// table does: `-d BROWSCAP=x` sets nothing.
pub(crate) fn startup_browscap() -> Option<String> {
    let value = startup_browscap_text()?;
    let value = value.split('\0').next().unwrap_or_default();
    (!value.is_empty()).then(|| value.to_string())
}

/// Returns the startup text of the `browscap` directive, which `ini_get()` reports: the last
/// `--ini` / `elephc.toml` value through the INI scanner, or `None` when none sets it.
pub(crate) fn startup_browscap_text() -> Option<String> {
    let value = ini_overrides()
        .into_iter()
        .rev()
        .find(|(name, _)| name == "browscap")
        .map(|(_, value)| value)?;
    Some(crate::opcache::directives::ini_scanner_value(&value).to_string())
}

/// Returns whether php-src shows a startup message instead of only logging it: the last
/// `display_startup_errors` override read as an INI boolean, on by default since PHP 8.0.
pub(crate) fn display_startup_errors_enabled() -> bool {
    ini_overrides()
        .iter()
        .rev()
        .find(|(name, _)| name == "display_startup_errors")
        .map(|(_, value)| ini_bool(crate::opcache::directives::ini_scanner_value(value)))
        .unwrap_or(true)
}

/// Returns whether the startup `variables_order` registers `$_SERVER`, as php-src's
/// `php_auto_globals_create_server()` decides: the last override contains `S` or `s`. Without
/// one, php-cli's `EGPCS` default does.
pub(crate) fn startup_server_variables_enabled() -> bool {
    ini_overrides()
        .iter()
        .rev()
        .find(|(name, _)| name == "variables_order")
        .is_none_or(|(_, value)| value.contains(['S', 's']))
}

/// Returns the seconds the startup `max_execution_time` arms, `0` for none.
pub(crate) fn startup_time_limit_seconds() -> i64 {
    time_limit_seconds(&startup_max_execution_time())
}

/// Reads `max_execution_time` the way php-src's `OnUpdateTimeout` and `zend_set_timeout_ex()`
/// do: `strtol()` (leading spaces, an optional sign, then decimal digits), and a negative value
/// or one above 999999999 arms no timer.
pub(crate) fn time_limit_seconds(text: &str) -> i64 {
    let bytes = text.as_bytes();
    let mut index = bytes
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .unwrap_or(bytes.len());
    let negative = bytes.get(index) == Some(&b'-');
    if matches!(bytes.get(index), Some(b'-' | b'+')) {
        index += 1;
    }
    let mut seconds: i64 = 0;
    for byte in bytes[index..].iter().take_while(|byte| byte.is_ascii_digit()) {
        if seconds <= crate::codegen_support::runtime::TIME_LIMIT_MAX_SECONDS {
            seconds = seconds * 10 + i64::from(byte - b'0');
        }
    }
    if negative || seconds > crate::codegen_support::runtime::TIME_LIMIT_MAX_SECONDS {
        0
    } else {
        seconds
    }
}

/// Returns the last compile-time `memory_limit` override in bytes, if one was supplied.
pub(crate) fn memory_limit_bytes() -> Option<usize> {
    INI_OVERRIDES.with(|entries| {
        entries
            .borrow()
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case("memory_limit"))
            .and_then(|(_, value)| startup_memory_limit_quantity(value).0)
    })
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

/// Reports whether the compiled binary renders default diagnostics as HTML.
///
/// PHP applies the last directive, so a later `html_errors=0` disables an earlier `=1`.
/// Without one, the web SAPI starts with php's built-in `On` and the CLI with its
/// hardcoded `Off` (php_cli.c's `INI_DEFAULT("html_errors", "0")`).
pub(crate) fn html_errors_enabled() -> bool {
    ini_overrides().iter().rev()
        .find(|(name, _)| name == "html_errors")
        .map_or_else(compile_is_web_sapi, |(_, value)| ini_bool(unquote_ini_value(value)))
}

/// Reports whether the compiled binary starts with `log_errors` on (last directive wins).
pub(crate) fn log_errors_enabled() -> bool {
    ini_overrides().iter().rev()
        .find(|(name, _)| name == "log_errors")
        .is_some_and(|(_, value)| ini_bool(unquote_ini_value(value)))
}

/// Returns the compiled `error_log` destination, or `None` when it is unset or empty.
///
/// The INI quotes are removed like the sibling directives' (`error_log=""` is unset), and
/// the value is cut at its first NUL byte, the C string php-src opens.
pub(crate) fn error_log_path() -> Option<String> {
    ini_overrides().iter().rev()
        .find(|(name, _)| name == "error_log")
        .map(|(_, value)| unquote_ini_value(value).split('\0').next().unwrap_or_default().to_string())
        .filter(|value| !value.is_empty())
}

/// Returns the compiled binary's nonempty `open_basedir` roots, unparsed.
///
/// PHP applies the last `open_basedir` directive, and the message it prints repeats the value
/// exactly as configured, so the prelude embeds this spelling rather than a normalized list.
pub(crate) fn open_basedir_roots() -> Option<String> {
    // PHP's last directive wins, including an empty one: `open_basedir` set and then cleared
    // disables confinement rather than restoring the earlier roots.
    ini_overrides().iter().rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("open_basedir"))
        .map(|(_, value)| unquote_ini_value(value).to_string())
        .filter(|value| !value.is_empty())
}

/// Removes PHP INI's matching single or double quotes around a directive value.
fn unquote_ini_value(value: &str) -> &str {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"'))
    {
        return &trimmed[1..trimmed.len() - 1];
    }
    trimmed
}

/// The directives behind `assert()`, in the order of their runtime index: `_assert_values`,
/// `_assert_texts` and the internal `__elephc_ini_assert_*` builtins address them by position.
pub(crate) const ASSERT_DIRECTIVES: [&str; 6] = [
    "zend.assertions",
    "assert.active",
    "assert.bail",
    "assert.warning",
    "assert.callback",
    "assert.exception",
];

/// php-src's built-in value of each assertion directive; `assert.callback` has none (NULL).
const ASSERT_DEFAULTS: [Option<&str>; 6] = [Some("1"), Some("1"), Some("0"), Some("1"), None, Some("1")];

/// Returns the startup text of each assertion directive: the last `--ini` / `elephc.toml`
/// value as php's INI scanner reads it (`off` becomes the empty string), or php-src's default,
/// and `None` for an `assert.callback` nothing configured.
pub(crate) fn startup_assertion_texts() -> [Option<String>; 6] {
    assertion_texts(&ini_overrides())
}

/// Returns the startup texts the given override list configures.
fn assertion_texts(overrides: &[(String, String)]) -> [Option<String>; 6] {
    std::array::from_fn(|index| {
        overrides
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(ASSERT_DIRECTIVES[index]))
            .map(|(_, value)| crate::opcache::directives::ini_scanner_value(value).to_string())
            .or_else(|| ASSERT_DEFAULTS[index].map(str::to_string))
    })
}

/// Returns the startup value of each assertion directive as `_assert_values` holds it: the
/// `zend.assertions` quantity, 0 or 1 for the four switches (`zend_ini_parse_bool()`), and 0 in
/// the callback's slot, whose value is the text itself.
pub(crate) fn startup_assertion_values() -> [i64; 6] {
    assertion_values(&startup_assertion_texts())
}

/// Parses the startup texts into `_assert_values` words.
fn assertion_values(texts: &[Option<String>; 6]) -> [i64; 6] {
    std::array::from_fn(|index| match (index, &texts[index]) {
        (0, Some(text)) => crate::opcache::directives::parse_ini_quantity(text).0,
        (4, _) | (_, None) => 0,
        (_, Some(text)) => i64::from(ini_bool(text)),
    })
}

/// Returns the lines php prints while it registers the assertion directives at startup, for
/// the given overrides, in its order: the quantity warning of `zend.assertions` (registered by
/// the engine), then the deprecation of each `assert.*` directive set away from its default,
/// in `PHP_INI_BEGIN` order. The `in Unknown on line 0` tail is dropped, as for the other
/// startup diagnostics the compile prints (`crate::entry::emit_ini_override_warnings`).
pub(crate) fn assertion_startup_diagnostics(overrides: &[(String, String)]) -> Vec<String> {
    let texts = assertion_texts(overrides);
    let values = assertion_values(&texts);
    let mut lines = Vec::new();
    if let Some(text) = &texts[0] {
        if let (_, Some(body)) = crate::opcache::directives::parse_ini_quantity(text) {
            lines.push(format!("Warning: Invalid \"zend.assertions\" setting. {body}"));
        }
    }
    for index in 1..6 {
        let deprecated = match index {
            2 => values[index] != 0,
            4 => texts[index].as_deref().is_some_and(|text| !text.is_empty()),
            _ => values[index] == 0,
        };
        if deprecated {
            lines.push(format!(
                "Deprecated: PHP Startup: {} INI setting is deprecated",
                ASSERT_DIRECTIVES[index]
            ));
        }
    }
    lines
}

/// The directives behind `highlight_string()` and `highlight_file()`, in the order of their
/// runtime index, which is also `ini_get_all()`'s: `_highlight_texts`, `_highlight_startup_texts`
/// and the internal `__elephc_ini_highlight_*` builtins address them by position.
pub(crate) const HIGHLIGHT_DIRECTIVES: [&str; 5] = [
    "highlight.comment",
    "highlight.default",
    "highlight.html",
    "highlight.keyword",
    "highlight.string",
];

/// php-src's built-in colour of each highlight directive (`HL_*_COLOR` in `zend_highlight.h`).
const HIGHLIGHT_DEFAULTS: [&str; 5] = ["#FF8000", "#0000BB", "#000000", "#007700", "#DD0000"];

/// Returns the startup text of each highlight directive: the last `--ini` / `elephc.toml` value
/// as php's INI scanner reads it, or php-src's default colour.
pub(crate) fn startup_highlight_texts() -> [String; 5] {
    highlight_texts(&ini_overrides())
}

/// Returns the startup texts the given override list configures.
fn highlight_texts(overrides: &[(String, String)]) -> [String; 5] {
    std::array::from_fn(|index| {
        overrides
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(HIGHLIGHT_DIRECTIVES[index]))
            .map_or(HIGHLIGHT_DEFAULTS[index], |(_, value)| crate::opcache::directives::ini_scanner_value(value))
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an override list from `(name, value)` pairs.
    fn overrides(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    /// The defaults are php-src's, the last override wins and the scanner spellings apply.
    #[test]
    fn assertion_startup_values_follow_the_ini_scanner_and_the_last_override() {
        let texts = assertion_texts(&[]);
        assert_eq!(assertion_values(&texts), [1, 1, 0, 1, 0, 1]);
        assert_eq!(texts[4], None);
        let texts = assertion_texts(&overrides(&[
            ("zend.assertions", "-1"),
            ("assert.active", "off"),
            ("assert.bail", "On"),
            ("assert.exception", "0"),
            ("assert.exception", "yes"),
            ("assert.callback", "handler"),
        ]));
        assert_eq!(texts[1].as_deref(), Some(""));
        assert_eq!(texts[2].as_deref(), Some("1"));
        assert_eq!(texts[4].as_deref(), Some("handler"));
        assert_eq!(assertion_values(&texts), [-1, 0, 1, 1, 0, 1]);
    }

    /// The highlight colours default to php-src's `HL_*_COLOR` values, and the last override
    /// of a directive wins, read as php's INI scanner reads it.
    #[test]
    fn highlight_startup_texts_follow_the_ini_scanner_and_the_last_override() {
        assert_eq!(highlight_texts(&[]), ["#FF8000", "#0000BB", "#000000", "#007700", "#DD0000"]);
        let texts = highlight_texts(&overrides(&[
            ("highlight.keyword", "red"),
            ("highlight.keyword", "blue"),
            ("highlight.html", "off"),
            ("highlight.string", "On"),
        ]));
        assert_eq!(texts, ["#FF8000", "#0000BB", "", "blue", "1"]);
    }

    /// php prints a deprecation only for a directive set away from its default, and the
    /// quantity warning of `zend.assertions` first.
    #[test]
    fn assertion_startup_diagnostics_match_php_startup() {
        assert!(assertion_startup_diagnostics(&[]).is_empty());
        assert!(assertion_startup_diagnostics(&overrides(&[("assert.active", "1"), ("assert.bail", "0")])).is_empty());
        assert_eq!(
            assertion_startup_diagnostics(&overrides(&[
                ("assert.exception", "0"),
                ("assert.callback", "cb"),
                ("assert.bail", "1"),
                ("zend.assertions", "2x"),
            ])),
            vec![
                "Warning: Invalid \"zend.assertions\" setting. Invalid quantity \"2x\": unknown multiplier \"x\", interpreting as \"2\" for backwards compatibility".to_string(),
                "Deprecated: PHP Startup: assert.bail INI setting is deprecated".to_string(),
                "Deprecated: PHP Startup: assert.callback INI setting is deprecated".to_string(),
                "Deprecated: PHP Startup: assert.exception INI setting is deprecated".to_string(),
            ]
        );
    }


    /// Verifies `max_execution_time` reads its seconds with `strtol()` and php-src's range.
    #[test]
    fn time_limit_seconds_follow_strtol_and_the_armed_range() {
        assert_eq!(time_limit_seconds("0"), 0);
        assert_eq!(time_limit_seconds("30"), 30);
        assert_eq!(time_limit_seconds(" 12x"), 12);
        assert_eq!(time_limit_seconds("\t+7"), 7);
        assert_eq!(time_limit_seconds("abc"), 0);
        assert_eq!(time_limit_seconds(""), 0);
        assert_eq!(time_limit_seconds("-3"), 0);
        assert_eq!(time_limit_seconds("999999999"), 999_999_999);
        assert_eq!(time_limit_seconds("1000000000"), 0);
        assert_eq!(time_limit_seconds("99999999999999999999999"), 0);
    }

    /// Verifies PHP's binary suffixes and the unlimited spellings.
    #[test]
    fn memory_limit_quantities_use_binary_multipliers() {
        assert_eq!(parse_memory_limit_bytes("8M"), Ok(Some(8 * 1024 * 1024)));
        assert_eq!(parse_memory_limit_bytes("16m"), Ok(Some(16 * 1024 * 1024)));
        assert_eq!(parse_memory_limit_bytes("1G"), Ok(Some(1024 * 1024 * 1024)));
        assert_eq!(parse_memory_limit_bytes("65536"), Ok(Some(65_536)));
        assert_eq!(parse_memory_limit_bytes("-1"), Ok(None));
        assert_eq!(parse_memory_limit_bytes("0"), Ok(None));
    }

    /// Verifies malformed values and overflowing quantities are rejected rather than clamped.
    #[test]
    fn invalid_memory_limit_is_rejected() {
        assert!(parse_memory_limit_bytes("oops").is_err());
        assert!(parse_memory_limit_bytes("12MB").is_err());
        assert!(parse_memory_limit_bytes("999999999999999999999G").is_err());
    }

    /// Verifies a suffix applies to the unsigned magnitude, so a value above `i64::MAX`
    /// wraps modulo 2^64 instead of becoming unlimited before the multiplier.
    #[test]
    fn startup_memory_limit_applies_suffix_to_the_unsigned_magnitude() {
        assert_eq!(
            super::startup_memory_limit_value("9223372036854784000K"),
            Some(8 * 1024 * 1024)
        );
    }

    /// Verifies the codegen-facing byte query applies the same unsigned startup result.
    #[test]
    fn memory_limit_bytes_uses_the_unsigned_startup_quantity() {
        super::set_ini_overrides(vec![(
            "memory_limit".to_string(),
            "9223372036854784000K".to_string(),
        )]);
        assert_eq!(super::memory_limit_bytes(), Some(8 * 1024 * 1024));
        super::set_ini_overrides(Vec::new());
    }

    /// Verifies startup parsing keeps `-1` unlimited but treats zero as a finite refused value.
    #[test]
    fn startup_memory_limit_distinguishes_unlimited_from_zero() {
        assert_eq!(super::parse_startup_memory_limit_bytes("-1"), Ok(None));
        assert_eq!(super::parse_startup_memory_limit_bytes("0"), Ok(Some(0)));
        assert_eq!(super::parse_startup_memory_limit_bytes("0K"), Ok(Some(0)));
        assert_eq!(
            super::parse_startup_memory_limit_bytes("1M"),
            Ok(Some(1024 * 1024))
        );
    }

    /// Verifies startup parsing accepts php-src's hexadecimal, octal, binary, and spaced
    /// suffixes, and maps unsigned overflow to the unlimited arena.
    #[test]
    fn startup_memory_limit_uses_php_quantity_rules() {
        assert_eq!(
            super::parse_startup_memory_limit_bytes("0x800000"),
            Ok(Some(8 * 1024 * 1024))
        );
        assert_eq!(super::parse_startup_memory_limit_bytes("010"), Ok(Some(8)));
        assert_eq!(super::parse_startup_memory_limit_bytes("0b1000"), Ok(Some(8)));
        assert_eq!(
            super::parse_startup_memory_limit_bytes("12 M"),
            Ok(Some(12 * 1024 * 1024))
        );
        assert_eq!(
            super::parse_startup_memory_limit_bytes("18446744073709551615"),
            Ok(None)
        );
        assert_eq!(
            super::parse_startup_memory_limit_bytes("-18446744073701163008"),
            Ok(None)
        );
    }


    /// Clears the per-thread overrides even when an assertion fails.
    struct OverrideRestore;

    impl Drop for OverrideRestore {
        /// Restores the no-override default for the current test thread.
        fn drop(&mut self) {
            set_ini_overrides(Vec::new());
        }
    }

    /// Verifies a later `html_errors` directive replaces an earlier one.
    #[test]
    fn last_html_errors_directive_wins() {
        let _restore = OverrideRestore;
        set_ini_overrides(vec![
            ("html_errors".to_string(), "1".to_string()),
            ("html_errors".to_string(), "0".to_string()),
        ]);
        assert!(!html_errors_enabled());
        set_ini_overrides(vec![
            ("html_errors".to_string(), "0".to_string()),
            ("html_errors".to_string(), "1".to_string()),
        ]);
        assert!(html_errors_enabled());
    }

    /// The compiled `log_errors` and `html_errors` parse like php's zend_ini_parse_bool, so
    /// `foo` is off, `On`/`yes`/`2` are on, and the names are matched exactly, as php does.
    #[test]
    fn compiled_error_switches_use_zend_ini_parse_bool() {
        let _restore = OverrideRestore;
        for (value, on) in [("foo", false), ("On", true), ("yes", true), ("2", true), ("0", false), ("\"on\"", true)] {
            set_ini_overrides(vec![("log_errors".to_string(), value.to_string()), ("html_errors".to_string(), value.to_string())]);
            assert_eq!(log_errors_enabled(), on, "{value}");
            assert_eq!(html_errors_enabled(), on, "{value}");
        }
        set_ini_overrides(vec![("LOG_ERRORS".to_string(), "1".to_string()), ("HTML_ERRORS".to_string(), "1".to_string())]);
        assert!(!log_errors_enabled());
        assert!(!html_errors_enabled());
    }

    /// The compiled `error_log` drops INI quotes like php (`error_log=""` leaves it unset,
    /// `"/x.log"` opens `/x.log`) and stops at a NUL byte.
    #[test]
    fn compiled_error_log_is_unquoted_like_php() {
        let _restore = OverrideRestore;
        for (value, path) in [("\"\"", None), ("''", None), ("\"/x.log\"", Some("/x.log")), ("/y.log\0z", Some("/y.log")), ("/plain.log", Some("/plain.log"))] {
            set_ini_overrides(vec![("error_log".to_string(), value.to_string())]);
            assert_eq!(error_log_path().as_deref(), path, "{value:?}");
        }
    }

    /// Verifies an empty final `open_basedir` disables confinement, as PHP does.
    #[test]
    fn empty_open_basedir_disables_roots() {
        let _restore = OverrideRestore;
        set_ini_overrides(vec![
            ("open_basedir".to_string(), "/tmp".to_string()),
            ("open_basedir".to_string(), String::new()),
        ]);
        assert_eq!(open_basedir_roots(), None);
        set_ini_overrides(vec![
            ("open_basedir".to_string(), String::new()),
            ("open_basedir".to_string(), "/tmp".to_string()),
        ]);
        assert_eq!(open_basedir_roots().as_deref(), Some("/tmp"));
    }
}

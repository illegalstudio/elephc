//! Per-thread compile profile state: PHP language profile, web SAPI flag, output target.

use std::cell::Cell;

use crate::php_version::PhpVersion;
use crate::platform::Target;

thread_local! {
    /// Selected PHP language profile and whether the current compilation uses web SAPI.
    static COMPILE_PROFILE: Cell<(PhpVersion, bool)> =
        const { Cell::new((PhpVersion::Php85, false)) };
    /// Output target selected for the current compilation (host when unset).
    static COMPILE_TARGET: Cell<Option<Target>> = const { Cell::new(None) };
}

/// Records the PHP language profile and SAPI mode of the current compilation.
pub fn set_compile_profile(php_version: PhpVersion, web: bool) {
    COMPILE_PROFILE.with(|profile| profile.set((php_version, web)));
}

/// Returns the PHP language profile this compilation targets (default: newest maintained).
pub fn compile_php_version() -> PhpVersion {
    COMPILE_PROFILE.with(|profile| profile.get().0)
}

/// Returns whether this compilation is a `--web` build (default: `false`, i.e. CLI).
pub fn compile_is_web_sapi() -> bool {
    COMPILE_PROFILE.with(|profile| profile.get().1)
}

/// Records the output target of the current compilation.
pub fn set_compile_target(target: Target) {
    COMPILE_TARGET.with(|slot| slot.set(Some(target)));
}

/// Returns the selected output target, defaulting to the host for direct codegen tests.
pub fn compile_target() -> Target {
    COMPILE_TARGET.with(Cell::get).unwrap_or_else(Target::detect_host)
}

pub const CORE_LOADED_EXTENSIONS: &[&str] = &[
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

pub const ASSERT_DIRECTIVES: [&str; 6] = [
    "zend.assertions",
    "assert.active",
    "assert.bail",
    "assert.warning",
    "assert.callback",
    "assert.exception",
];


pub const HIGHLIGHT_DIRECTIVES: [&str; 5] = [
    "highlight.comment",
    "highlight.default",
    "highlight.html",
    "highlight.keyword",
    "highlight.string",
];


/// INI key whose change invalidates the error-reporting text baked at compile time.
pub const REPORTING_TEXT_INVALIDATED: &str = "__elephc_ini_reporting_changed";
/// The resource kind id PHP assigns to process resources.
pub const PROCESS_RESOURCE_KIND: u64 = 15;

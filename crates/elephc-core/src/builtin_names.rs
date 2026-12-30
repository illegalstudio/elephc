//! Global set of builtin function names, populated by the root crate's builtin
//! registry and queried by `elephc-ir` (split step 17) so `ir` can recognize
//! first-class callables of builtins without depending on `builtins::registry`.

use std::collections::HashSet;
use std::sync::OnceLock;

use elephc_chopper::syntax::names::php_symbol_key;

static BUILTIN_NAMES: OnceLock<HashSet<String>> = OnceLock::new();

/// Registers the builtin function names. Called once by the root's builtin registry
/// when it builds its lookup map; later calls are ignored.
pub fn register_builtin_names<'a>(names: impl Iterator<Item = &'a str>) {
    let _ = BUILTIN_NAMES.set(names.map(|name| php_symbol_key(name)).collect());
}

/// Returns whether `name` names a registered builtin function. A leading `\\` is
/// stripped and the name is ASCII-lowercased, matching `builtins::registry::lookup`.
pub fn is_builtin_name(name: &str) -> bool {
    let key = php_symbol_key(name.trim_start_matches('\\'));
    BUILTIN_NAMES
        .get()
        .is_some_and(|set| set.contains(key.as_str()))
}

/// The hidden interface every wrapper of a hosted object implements.
pub const OBJECT_INTERFACE: &str = "__ElephcPhpExtObject";
/// The wrapper method returning the engine object's debug table.
pub const DEBUG_INFO_METHOD: &str = "__elephcDebugInfo";
/// The protected wrapper property repeating its object-table slot.
pub const HANDLE_PROPERTY: &str = "__elephcHandle";

/// The hidden object table holding each wrapper's engine object.
pub const OBJECT_TABLE: &str = "__ElephcPhpExtObjects";

pub const DATE_PROCEDURAL_ALIASES: &[&str] = &[
    "idate",
    "mktime",
    "gmmktime",
    "date_create",
    "date_create_immutable",
    "date_create_from_format",
    "date_create_immutable_from_format",
    "date_parse_from_format",
    "date_parse",
    "date_sun_info",
    "date_sunrise",
    "date_sunset",
    "strptime",
    "timezone_name_from_abbr",
    "cal_to_jd",
    "cal_from_jd",
    "cal_days_in_month",
    "cal_info",
    "gregoriantojd",
    "jdtogregorian",
    "juliantojd",
    "jdtojulian",
    "frenchtojd",
    "jdtofrench",
    "jewishtojd",
    "jdtojewish",
    "jddayofweek",
    "jdmonthname",
    "jdtounix",
    "unixtojd",
    "easter_days",
    "easter_date",
    "gettimeofday",
    "date_get_last_errors",
    "strftime",
    "gmstrftime",
    "timezone_open",
    "timezone_identifiers_list",
    "timezone_location_get",
    "timezone_transitions_get",
    "timezone_abbreviations_list",
    "timezone_version_get",
    "date_interval_create_from_date_string",
    "date_diff",
    "date_format",
    "date_add",
    "date_sub",
    "date_modify",
    "date_timestamp_get",
    "date_timestamp_set",
    "date_timezone_get",
    "date_timezone_set",
    "date_offset_get",
    "date_date_set",
    "date_isodate_set",
    "date_time_set",
    "date_interval_format",
    "timezone_name_get",
    "timezone_offset_get",
];

/// Returns true when `name` is a date/time procedural alias (case-insensitive on the
/// last namespace segment, matching the resolver's rewrite behavior).
pub fn is_date_procedural_alias(name: &str) -> bool {
    let bare = name
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    DATE_PROCEDURAL_ALIASES.contains(&bare.as_str())
}

/// The date/time procedural alias table, shared with the name resolver.
pub fn date_procedural_alias_names() -> &'static [&'static str] {
    DATE_PROCEDURAL_ALIASES
}

/// Maps the fileinfo prelude's mutating entry points to their reflected `true` return type.
pub fn fileinfo_reflection_return_type(owner: &str) -> Option<&'static str> {
    let owner = elephc_chopper::syntax::names::php_symbol_key(owner.trim_start_matches('\\'));
    matches!(
        owner.as_str(),
        "finfo_close" | "finfo_set_flags" | "finfo::set_flags"
    )
    .then_some("true")
}

/// The `--web` application lifecycle hooks injected by the web prelude.
pub const WEB_APPLICATION_READY: &str = "__elephc_web_application_ready";
pub const WEB_APPLICATION_REQUEST: &str = "__elephc_web_application_request";
pub const WEB_APPLICATION_SHUTDOWN: &str = "__elephc_web_application_shutdown";
pub const WEB_APPLICATION_CONTEXT_OPTION: &str = "__elephc_web_application_context_option";
/// The opcache preload startup function name.
pub const PRELOAD_STARTUP_FN: &str = "__elephc_opcache_run_preload";

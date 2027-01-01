//! Purpose:
//! Resolves the syslog INI directives a compilation carries into the values the system logger
//! starts with.
//!
//! Called from:
//! - The runtime data emitter, which bakes the values `__rt_syslog` and its siblings read.
//!
//! Key details:
//! - `syslog.ident` and `syslog.facility` are `PHP_INI_SYSTEM`: the compiled value holds for the
//!   whole run. `syslog.filter` is `PHP_INI_ALL`: the compiled value is where a program and
//!   every `--web` request start, and `ini_set()` moves the live word.
//! - Names match exactly, as in the shared Core INI store `ini_get()` reads, and values go
//!   through php's INI scanner spellings (`Off` is empty).
//! - php-src refuses an unknown filter or facility without a message and keeps the default.

use elephc_builtin_contract::mbstring_abi::ini::core::{syslog_facility, syslog_filter};

/// The syslog directives as the system logger uses them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyslogConfig {
    /// `syslog.ident`: the prefix of a log that no `openlog()` opened.
    pub ident: String,
    /// `syslog.facility`: the `LOG_*` number of such a log.
    pub facility: u32,
    /// `syslog.filter` as php-src's `PHP_SYSLOG_FILTER_*` number.
    pub filter: usize,
}

/// Resolves the syslog directives from an override list. The last override of a name counts,
/// even when php refuses it.
pub(crate) fn syslog_config(overrides: &[(String, String)]) -> SyslogConfig {
    let setting = |name: &str| {
        overrides
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| crate::opcache::directives::ini_scanner_value(value))
    };
    let facility = setting("syslog.facility").and_then(|value| syslog_facility(value.as_bytes()));
    let filter = setting("syslog.filter").and_then(|value| syslog_filter(value.as_bytes()));
    SyslogConfig {
        ident: setting("syslog.ident").unwrap_or("php").to_string(),
        facility: facility.or_else(|| syslog_facility(b"LOG_USER")).expect("php's default facility"),
        filter: filter.or_else(|| syslog_filter(b"no-ctrl")).expect("php's default filter"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resolves `(name, value)` pairs into the ident, the facility and the filter.
    fn resolve(pairs: &[(&str, &str)]) -> (String, u32, usize) {
        let overrides: Vec<_> = pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let config = syslog_config(&overrides);
        (config.ident, config.facility, config.filter)
    }

    /// Without overrides the log opens as `php` with `LOG_USER` and filters with `no-ctrl`.
    #[test]
    fn syslog_config_defaults_match_php() {
        assert_eq!(resolve(&[]), ("php".into(), 8, 1));
    }

    /// The last override wins, scanner spellings apply and refused values keep the defaults.
    #[test]
    fn syslog_config_reads_overrides() {
        assert_eq!(
            resolve(&[("syslog.ident", "a"), ("syslog.ident", "app"), ("syslog.facility", "local3"), ("syslog.filter", "raw")]),
            ("app".into(), 152, 3)
        );
        assert_eq!(resolve(&[("syslog.ident", "Off"), ("syslog.facility", "LOG_MAIL")]), (String::new(), 16, 1));
        assert_eq!(resolve(&[("syslog.filter", "raw"), ("syslog.filter", "bogus"), ("syslog.facility", "8")]), ("php".into(), 8, 1));
        assert_eq!(resolve(&[("SYSLOG.ident", "ignored"), ("Syslog.Filter", "raw")]), ("php".into(), 8, 1));
    }
}

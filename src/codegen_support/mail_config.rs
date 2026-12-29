//! Purpose:
//! Resolves the mail INI directives a compilation carries into the values `mail()` runs with.
//!
//! Called from:
//! - The runtime data emitter, which bakes the values `__rt_mail` reads.
//! - `crate::entry::emit_ini_override_warnings()` for the startup error of `mail.cr_lf_mode`.
//!
//! Key details:
//! - Every directive `mail()` reads on Unix is `PHP_INI_SYSTEM` or `PHP_INI_PERDIR`: `ini_set()`
//!   refuses it, so the compiled value holds for the whole run.
//! - Names match exactly, as in the shared Core INI store `ini_get()` reads, and values go
//!   through php's INI scanner spellings (`On` is `1`, `Off` is empty).
//! - A refused value (an unknown `mail.cr_lf_mode`, a NUL byte in
//!   `mail.force_extra_parameters`) leaves php's default in place.
//! - php 8.6 reads an empty `sendmail_path` or `mail.force_extra_parameters` as unset; earlier
//!   versions run the empty command and drop the call's parameters.
//! - `mail.cr_lf_mode` exists from php 8.5 and `mail.mixed_lf_and_crlf` from 8.2; an earlier
//!   version ignores them.

use elephc_builtin_contract::mbstring_abi::ini::core::MAIL_CR_LF_MODES;

use crate::php_version::PhpVersion;

/// The mail directives as `mail()` uses them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MailConfig {
    /// `sendmail_path`: the shell command the message is piped to.
    pub sendmail_path: String,
    /// `mail.force_extra_parameters`: replaces the call's `$additional_params` when set.
    pub force_extra_parameters: Option<String>,
    /// `mail.log`: a file, or `syslog`; `None` when unset or empty.
    pub log: Option<String>,
    /// `mail.add_x_header`: whether to add `X-PHP-Originating-Script`.
    pub add_x_header: bool,
    /// Whether the message separates its lines with `\r\n`: `mail.cr_lf_mode=crlf` without
    /// `mail.mixed_lf_and_crlf`.
    pub crlf: bool,
    /// Whether `mail.cr_lf_mode=lf` also rewrites the `\r\n` of the message body to `\n`.
    pub convert_message: bool,
    /// php 8.6 with an empty `sendmail_path`: `mail()` answers `false` and runs nothing.
    pub no_command: bool,
    /// php 8.6: messages print a header name past its first NUL byte.
    pub whole_names: bool,
}

/// Returns the last override of `name`, as php's INI scanner reads it.
fn setting<'a>(overrides: &'a [(String, String)], name: &str) -> Option<&'a str> {
    overrides
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| crate::opcache::directives::ini_scanner_value(value))
}

/// Resolves the mail directives from an override list, as `version` of php reads them.
pub(crate) fn mail_config(overrides: &[(String, String)], version: PhpVersion) -> MailConfig {
    let empty_is_unset = version >= PhpVersion::Php86;
    let switch = |name| setting(overrides, name).is_some_and(super::ini_bool);
    // php accepts an empty mode and names no separator for it (`ZEND_ASSERT(0)` in
    // `php_mail()`); its release builds separate with "\n" and leave the message alone.
    let mode = setting(overrides, "mail.cr_lf_mode")
        .filter(|_| version >= PhpVersion::Php85)
        .filter(|mode| mode.is_empty() || MAIL_CR_LF_MODES.contains(mode))
        .unwrap_or("crlf");
    let sendmail_path = setting(overrides, "sendmail_path").unwrap_or("/usr/sbin/sendmail -t -i");
    MailConfig {
        sendmail_path: sendmail_path.to_string(),
        force_extra_parameters: setting(overrides, "mail.force_extra_parameters")
            .filter(|value| !value.contains('\0') && !(empty_is_unset && value.is_empty()))
            .map(str::to_string),
        log: setting(overrides, "mail.log").filter(|value| !value.is_empty()).map(str::to_string),
        add_x_header: switch("mail.add_x_header"),
        crlf: mode == "crlf" && !(version >= PhpVersion::Php82 && switch("mail.mixed_lf_and_crlf")),
        convert_message: mode == "lf",
        no_command: empty_is_unset && sendmail_path.is_empty(),
        whole_names: empty_is_unset,
    }
}

/// Returns the line php prints at startup when it refuses `mail.cr_lf_mode`; the default mode
/// stays in place and the program still runs. A `version` before 8.5 does not know the directive.
pub(crate) fn mail_startup_diagnostic(overrides: &[(String, String)], version: PhpVersion) -> Option<String> {
    let mode = setting(overrides, "mail.cr_lf_mode")?;
    (version >= PhpVersion::Php85 && !mode.is_empty() && !MAIL_CR_LF_MODES.contains(&mode)).then(|| {
        let accepted = MAIL_CR_LF_MODES.map(|mode| format!("\"{mode}\"")).join(", ");
        format!(
            "Fatal error: PHP Startup: Invalid value \"{mode}\" for mail.cr_lf_mode. Must be one of: {accepted}"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an override list from `(name, value)` pairs.
    fn overrides(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    /// Without overrides, `mail()` pipes CRLF-separated headers to php's default sendmail.
    #[test]
    fn mail_config_defaults_match_php() {
        assert_eq!(
            mail_config(&[], PhpVersion::Php85),
            MailConfig {
                sendmail_path: "/usr/sbin/sendmail -t -i".into(),
                force_extra_parameters: None,
                log: None,
                add_x_header: false,
                crlf: true,
                convert_message: false,
                no_command: false,
                whole_names: false,
            }
        );
        assert_eq!(mail_startup_diagnostic(&[], PhpVersion::Php85), None);
    }

    /// The last override wins, scanner spellings apply, and the line modes combine as in php.
    #[test]
    fn mail_config_reads_overrides() {
        let config = mail_config(&overrides(&[
            ("sendmail_path", "/bin/false"), ("sendmail_path", "cat > out"), ("mail.log", ""),
            ("mail.add_x_header", "On"), ("mail.mixed_lf_and_crlf", "yes"),
            ("mail.force_extra_parameters", "-f a@b"), ("SENDMAIL_PATH", "ignored"),
        ]), PhpVersion::Php85);
        assert_eq!(config.sendmail_path, "cat > out");
        assert_eq!(config.force_extra_parameters.as_deref(), Some("-f a@b"));
        assert_eq!((config.log, config.add_x_header, config.crlf, config.convert_message), (None, true, false, false));
        for (mode, crlf, convert) in [("crlf", true, false), ("lf", false, true), ("mixed", false, false), ("os", false, false),
            ("", false, false), ("Off", false, false)] {
            let config = mail_config(&overrides(&[("mail.cr_lf_mode", mode)]), PhpVersion::Php85);
            assert_eq!((config.crlf, config.convert_message), (crlf, convert), "{mode}");
        }
    }

    /// php 8.6 reads an empty command and empty forced parameters as unset; 8.5 uses them.
    #[test]
    fn mail_config_reads_empty_texts_by_version() {
        for empty in ["", "Off"] {
            let empty = overrides(&[("sendmail_path", empty), ("mail.force_extra_parameters", empty)]);
            let old = mail_config(&empty, PhpVersion::Php85);
            assert_eq!((old.force_extra_parameters.as_deref(), old.no_command, old.whole_names), (Some(""), false, false));
            let new = mail_config(&empty, PhpVersion::Php86);
            assert_eq!((new.force_extra_parameters, new.no_command, new.whole_names), (None, true, true));
        }
        assert!(!mail_config(&[], PhpVersion::Php86).no_command);
    }

    /// A version older than a line mode directive ignores it, its startup error included.
    #[test]
    fn mail_config_ignores_line_modes_a_version_does_not_know() {
        let modes = overrides(&[("mail.cr_lf_mode", "lf")]);
        let mixed = overrides(&[("mail.mixed_lf_and_crlf", "1")]);
        for (version, mode_works, mixed_works) in [
            (PhpVersion::Php81, false, false), (PhpVersion::Php82, false, true),
            (PhpVersion::Php84, false, true), (PhpVersion::Php85, true, true),
        ] {
            let config = mail_config(&modes, version);
            assert_eq!((config.crlf, config.convert_message), (!mode_works, mode_works), "{version:?}");
            assert_eq!(mail_config(&mixed, version).crlf, !mixed_works, "{version:?}");
            let bogus = overrides(&[("mail.cr_lf_mode", "bogus")]);
            assert_eq!(mail_startup_diagnostic(&bogus, version).is_some(), mode_works, "{version:?}");
        }
    }

    /// An unknown line mode prints php's startup error and keeps `crlf`.
    #[test]
    fn mail_config_refuses_an_unknown_line_mode() {
        let bogus = overrides(&[("mail.cr_lf_mode", "bogus")]);
        assert!(mail_config(&bogus, PhpVersion::Php85).crlf);
        assert_eq!(
            mail_startup_diagnostic(&bogus, PhpVersion::Php85).as_deref(),
            Some("Fatal error: PHP Startup: Invalid value \"bogus\" for mail.cr_lf_mode. Must be one of: \"crlf\", \"lf\", \"mixed\", \"os\"")
        );
        for accepted in ["lf", "", "Off"] {
            assert_eq!(mail_startup_diagnostic(&overrides(&[("mail.cr_lf_mode", accepted)]), PhpVersion::Php85), None, "{accepted}");
        }
    }
}

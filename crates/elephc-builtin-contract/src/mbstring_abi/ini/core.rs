//! Purpose:
//! Declares the Core INI settings consumed by mbstring query parsing and the mail settings
//! behind `mail()`.
//!
//! Called from:
//! - Compiler startup selection and the shared Core request-state provider.
//!
//! Key details:
//! - Raw defaults and access masks follow PHP 8.5; names use exact byte matching.
//! - These are Core directives, independent of the mbstring extension's own catalog.
//! - The mail settings only report here: `mail()` reads the values compiled into the binary.

use super::catalog::Directive;

/// Stable indices in sorted Core directive storage.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Key {
    Separators, DisplayErrors, FilterDefault, FilterFlags,
    MailAddXHeader, MailCrLfMode, MailForceExtraParameters, MailLog, MailMixedLfAndCrlf,
    MaxNesting, MaxVariables, OpenBaseDir, SendmailFrom, SendmailPath, Smtp, SmtpPort,
}

/// Core declarations needed by the query parser, its diagnostic policy and `mail()`, in PHP's
/// case-insensitive name order.
pub const DIRECTIVES: [Directive; 16] = [
    Directive { name: "arg_separator.input", default: Some("&"), access: 6 },
    Directive { name: "display_errors", default: Some("1"), access: 7 },
    Directive { name: "filter.default", default: Some("unsafe_raw"), access: 6 },
    Directive { name: "filter.default_flags", default: Some(""), access: 6 },
    Directive { name: "mail.add_x_header", default: Some("0"), access: 6 },
    Directive { name: "mail.cr_lf_mode", default: Some("crlf"), access: 6 },
    Directive { name: "mail.force_extra_parameters", default: None, access: 6 },
    Directive { name: "mail.log", default: None, access: 6 },
    Directive { name: "mail.mixed_lf_and_crlf", default: Some("0"), access: 6 },
    Directive { name: "max_input_nesting_level", default: Some("64"), access: 6 },
    Directive { name: "max_input_vars", default: Some("1000"), access: 6 },
    // PHP_INI_ALL: php-src's ext/curl checks read it through PG(open_basedir) and the
    // fixture `ini_set("open_basedir", …)` changes it at run time. The catalog default is
    // PHP's empty value (no restriction).
    Directive { name: "open_basedir", default: Some(""), access: 7 },
    Directive { name: "sendmail_from", default: None, access: 7 },
    Directive { name: "sendmail_path", default: Some("/usr/sbin/sendmail -t -i"), access: 4 },
    Directive { name: "SMTP", default: Some("localhost"), access: 7 },
    Directive { name: "smtp_port", default: Some("25"), access: 7 },
];

/// Core startup handler order, before extension INI registration.
pub const REGISTRATION_ORDER: [Key; 16] = [
    Key::DisplayErrors, Key::Separators, Key::FilterDefault, Key::FilterFlags, Key::MaxNesting,
    Key::MaxVariables, Key::OpenBaseDir, Key::Smtp, Key::SmtpPort, Key::MailAddXHeader,
    Key::MailMixedLfAndCrlf, Key::MailCrLfMode, Key::MailLog, Key::SendmailFrom, Key::SendmailPath,
    Key::MailForceExtraParameters,
];

/// The spellings `mail.cr_lf_mode` accepts, in the order php's startup error lists them.
pub const MAIL_CR_LF_MODES: [&str; 4] = ["crlf", "lf", "mixed", "os"];

/// Parses the Core `display_errors` directive into php's display mode.
///
/// `0` disables the display copy, `1` renders it through the output layer (the CLI
/// default), `2` sends it to stderr. Textual modes and php's unsigned-byte C integer
/// conversion are both honoured, and an unparsable value keeps the enabled mode.
pub fn display_errors_mode(input: &[u8]) -> u8 {
    let names = [b"on".as_slice(), b"yes", b"true", b"stdout"];
    if names.iter().any(|name| input.eq_ignore_ascii_case(name)) {
        return 1;
    }
    if input.eq_ignore_ascii_case(b"stderr") {
        return 2;
    }
    let digits: Vec<u8> = input
        .iter()
        .copied()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take_while(|byte| byte.is_ascii_digit())
        .collect();
    let mode = digits
        .iter()
        .fold(0u8, |value, digit| value.wrapping_mul(10).wrapping_add(digit - b'0'));
    if mode > 2 { 1 } else { mode }
}

/// Looks up a supported Core directive without accepting case changes or embedded NUL suffixes.
pub fn lookup(name: &[u8]) -> Option<Key> {
    REGISTRATION_ORDER.into_iter().find(|key| DIRECTIVES[*key as usize].name.as_bytes() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key indexes its own directive, and the table keeps PHP's case-insensitive order.
    #[test]
    fn core_directives_are_sorted_and_registered_once() {
        let names: Vec<_> = DIRECTIVES.iter().map(|entry| entry.name.to_ascii_lowercase()).collect();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
        let mut indexes: Vec<_> = REGISTRATION_ORDER.iter().map(|key| *key as usize).collect();
        indexes.sort_unstable();
        assert_eq!(indexes, (0..DIRECTIVES.len()).collect::<Vec<_>>());
        for (key, name) in [
            (Key::MailAddXHeader, "mail.add_x_header"), (Key::MailCrLfMode, "mail.cr_lf_mode"),
            (Key::MailForceExtraParameters, "mail.force_extra_parameters"), (Key::MailLog, "mail.log"),
            (Key::MailMixedLfAndCrlf, "mail.mixed_lf_and_crlf"), (Key::MaxNesting, "max_input_nesting_level"),
            (Key::MaxVariables, "max_input_vars"), (Key::OpenBaseDir, "open_basedir"),
            (Key::SendmailFrom, "sendmail_from"), (Key::SendmailPath, "sendmail_path"),
            (Key::Smtp, "SMTP"), (Key::SmtpPort, "smtp_port"),
        ] {
            assert_eq!(DIRECTIVES[key as usize].name, name);
        }
    }
}

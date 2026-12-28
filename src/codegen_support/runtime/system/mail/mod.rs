//! Purpose:
//! Groups the runtime helpers and data behind `mail()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, the runtime data emitters and
//!   the lowering in `crate::codegen::lower_inst::builtins::mail`.
//!
//! Key details:
//! - The texts live in the shared runtime object; the settings live in the program's data,
//!   because `--ini` and `elephc.toml` select them per program.

mod headers;
mod send;

pub use headers::{
    HEADERS_BAD_ITEM, HEADERS_BAD_VALUE, HEADERS_OK, HEADERS_RECORD_WORDS, HEADERS_TYPE_ERROR, HEADERS_VALUE_ERROR,
};
pub use send::{
    MAIL_EXTRA, MAIL_HEADERS, MAIL_MESSAGE, MAIL_OWNED_STRINGS, MAIL_REQUEST_BYTES, MAIL_SUBJECT, MAIL_TO,
};

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::mail_config::MailConfig;
use send::{
    CONFIG_COMMAND, CONFIG_COMMAND_LEN, CONFIG_FLAGS, CONFIG_LOG, CONFIG_LOG_LEN, FLAG_CONVERT, FLAG_CRLF,
    FLAG_NO_COMMAND, FLAG_SYSLOG, FLAG_WHOLE_NAMES, FLAG_X_HEADER,
};

/// Emits every `__rt_mail_*` helper; `web` selects the web bridge's `popen()`.
pub fn emit_mail(emitter: &mut Emitter, web: bool) {
    headers::emit_headers(emitter);
    send::emit_send(emitter, web);
}

/// Escapes `text` for an assembler string directive, one octal escape per special byte.
fn escaped(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b' '..=b'~' if byte != b'"' && byte != b'\\' => (byte as char).to_string(),
            _ => format!("\\{byte:03o}"),
        })
        .collect()
}

/// Emits the texts the helpers read.
pub(crate) fn emit_mail_data(out: &mut String) {
    for (symbol, text) in headers::texts().into_iter().chain(send::texts()) {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{}\"\n", escaped(text)));
    }
}

/// Emits the program's mail settings: two texts, NUL-terminated for the C library, their
/// pointers and lengths, and the switches.
pub(crate) fn emit_mail_config_data(out: &mut String, config: &MailConfig) {
    let log = config.log.as_deref().unwrap_or("");
    let flags = [
        (log == "syslog", FLAG_SYSLOG),
        (config.add_x_header, FLAG_X_HEADER),
        (config.crlf, FLAG_CRLF),
        (config.convert_message, FLAG_CONVERT),
        (config.no_command, FLAG_NO_COMMAND),
        (config.whole_names, FLAG_WHOLE_NAMES),
    ]
    .into_iter()
    .filter(|(set, _)| *set)
    .map(|(_, flag)| flag)
    .sum::<i64>();
    out.push_str(".p2align 3\n");
    for (pointer, length, text) in
        [(CONFIG_COMMAND, CONFIG_COMMAND_LEN, config.sendmail_path.as_str()), (CONFIG_LOG, CONFIG_LOG_LEN, log)]
    {
        out.push_str(&format!(".globl {pointer}\n{pointer}:\n    .quad {pointer}_text\n"));
        out.push_str(&format!(".globl {length}\n{length}:\n    .quad {}\n", text.len()));
    }
    out.push_str(&format!(".globl {CONFIG_FLAGS}\n{CONFIG_FLAGS}:\n    .quad {flags}\n"));
    for (pointer, text) in [(CONFIG_COMMAND, config.sendmail_path.as_str()), (CONFIG_LOG, log)] {
        out.push_str(&format!("{pointer}_text:\n    .ascii \"{}\\000\"\n", escaped(text)));
    }
    // The words that follow in the program's data need their alignment back.
    out.push_str(".p2align 3\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target emits the five helpers, and the web build opens the command through the
    /// bridge's wrapper instead of the C library's `popen()`.
    #[test]
    fn mail_helpers_are_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for web in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_mail(&mut emitter, web);
                let assembly = emitter.output();
                for helper in ["headers", "clean", "log", "send", "release"] {
                    assert!(assembly.contains(&format!("__rt_mail_{helper}:")), "{name}: {helper}");
                }
                assert_eq!(assembly.contains("elephc_web_application_popen"), web, "{name}");
                // The C library reports a refused shell this way only on some systems, so no
                // compiled fixture reaches this warning.
                assert!(assembly.contains("_mail_w_denied"), "{name}");
            }
        }
    }

    /// The program's data holds both texts NUL-terminated, their lengths without the
    /// terminator, and the switches as one word.
    #[test]
    fn mail_config_data_escapes_texts_and_packs_switches() {
        let mut out = String::new();
        emit_mail_config_data(&mut out, &MailConfig {
            sendmail_path: "cat \"x\"".to_string(),
            force_extra_parameters: None,
            log: Some("syslog".to_string()),
            add_x_header: true,
            crlf: false,
            convert_message: true,
            no_command: false,
            whole_names: true,
        });
        assert!(out.contains(".ascii \"cat \\042x\\042\\000\""), "{out}");
        assert!(out.contains("_mail_sendmail_path_len:\n    .quad 7\n"), "{out}");
        let flags = FLAG_SYSLOG + FLAG_X_HEADER + FLAG_CONVERT + FLAG_WHOLE_NAMES;
        assert!(out.contains(&format!("_mail_flags:\n    .quad {flags}\n")), "{out}");
    }
}

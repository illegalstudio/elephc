//! Purpose:
//! Reads the request body for `request_parse_body()`: the checks, limits and messages of php-src's
//! `sapi_read_post_data()`, `rfc1867_post_handler()` and `php_std_post_handler()`.
//!
//! Called from:
//! - The injected `request_parse_body()` declaration, through the C-ABI functions below.
//! - `crate::request_state::release_uploads()`, when a request ends or the next one begins.
//!
//! Key details:
//! - The answer is `[$post, $files]` in the format `unserialize()` reads, so names and values keep
//!   every byte, whatever `max_input_vars` the `parse_str` engine runs with.
//! - php throws where a multipart body breaks a rule and only warns for a urlencoded one.
//! - A body can be read once. php has already read the one of a `POST` request, for `$_POST`.
//! - The server's `--max-body-size` and `--max-file-uploads` are the defaults of
//!   `post_max_size` and `max_file_uploads`; `upload_max_filesize` has none beyond the former.

use elephc_memory_contract::Charge;
use std::ffi::CString;

use crate::files_tree::{Table, Value};
use crate::input;
use crate::uploads::{self, Limits};

/// The options of `request_parse_body()`, indexed as the declaration numbers them.
#[derive(Clone, Copy, Default)]
struct Options {
    /// Values given by the caller, in the order of [`Options::get`]'s indices.
    values: [Option<i64>; 5],
}

/// Index of `max_file_uploads`.
const MAX_FILE_UPLOADS: usize = 0;
/// Index of `max_input_vars`.
const MAX_INPUT_VARS: usize = 1;
/// Index of `max_multipart_body_parts`.
const MAX_MULTIPART_BODY_PARTS: usize = 2;
/// Index of `post_max_size`.
const POST_MAX_SIZE: usize = 3;
/// Index of `upload_max_filesize`.
const UPLOAD_MAX_FILESIZE: usize = 4;

impl Options {
    /// Returns the caller's value of an option, or `default`.
    fn get(&self, index: usize, default: i64) -> i64 {
        self.values[index].unwrap_or(default)
    }
}

/// What one call answers.
#[derive(Default)]
struct Answer {
    /// `[$post, $files]`, serialized. Empty when `thrown` is set.
    result: Vec<u8>,
    /// The message to throw or to warn with, empty for none.
    message: String,
    /// Whether `message` is a `RequestParseBodyException`.
    thrown: bool,
    /// Whether the call read the body.
    consumed: bool,
    /// The temporary files it created.
    spooled: Vec<CString>,
    /// What the stored answer counts against `memory_limit`.
    charge: Option<Charge>,
}

impl Answer {
    /// The answer that throws `message`.
    fn throwing(message: impl Into<String>) -> Self {
        Self { message: message.into(), thrown: true, ..Self::default() }
    }
}

/// The state `request_parse_body()` keeps within one request.
struct State {
    /// The options of the call being prepared.
    options: Options,
    /// The last answer, which the declaration copies out.
    answer: Answer,
    /// Whether the body was read, by an earlier call or through `php://input`.
    consumed: bool,
    /// Whether a call consumed a multipart body, which php does not keep for `php://input`.
    input_gone: bool,
    /// Every temporary file created for the request.
    spooled: Vec<CString>,
}

/// One request runs at a time on the thread that owns it, like the state of `request_state`.
static mut STATE: State = State {
    options: Options { values: [None; 5] },
    answer: Answer { result: Vec::new(), message: String::new(), thrown: false, consumed: false, spooled: Vec::new(), charge: None },
    consumed: false,
    input_gone: false,
    spooled: Vec::new(),
};

/// Returns the request's state.
///
/// # Safety
/// The caller must be on the thread that runs the handler and hold no other reference to it.
unsafe fn state() -> &'static mut State {
    &mut *core::ptr::addr_of_mut!(STATE)
}

/// Serializes `[$post, $files]`.
fn pair(post: &Table, files: &Table) -> Vec<u8> {
    const OPEN: &[u8] = b"a:2:{i:0;";
    let len = OPEN.len() + post.serialized_len() + b"i:1;".len() + files.serialized_len() + 1;
    // Held while the answer is built; the caller charges the finished answer.
    let _building = Charge::new(len);
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(OPEN);
    post.serialize(&mut out);
    out.extend_from_slice(b"i:1;");
    files.serialize(&mut out);
    out.push(b'}');
    out
}

/// Registers the variables of a urlencoded `query`. Like `add_post_vars()`, it stops after the
/// first one past `limit`, which it has registered by then, and answers whether it did.
fn register_query(query: &[u8], limit: u64, table: &mut Table) -> bool {
    let query = query.strip_suffix(b"&").unwrap_or(query);
    if query.is_empty() {
        return false;
    }
    for (index, field) in query.split(|&byte| byte == b'&').enumerate() {
        let (name, value) = match field.iter().position(|&byte| byte == b'=') {
            Some(at) => (&field[..at], &field[at + 1..]),
            None => (field, &b""[..]),
        };
        table.register(&input::url_decode(name), input::max_nesting(), Value::Str(input::url_decode(value)));
        if index as u64 >= limit {
            return true;
        }
    }
    false
}

/// Answers one call for a request body. `content_type` is the request's header and `consumed`
/// says that `body` has been read already; its length still counts.
fn answer(content_type: Option<&str>, body: &[u8], consumed: bool, options: Options) -> Answer {
    let Some(content_type) = content_type else {
        return Answer::throwing("Request does not provide a content type");
    };
    let kind = content_type.split([';', ',', ' ']).next().unwrap_or("").to_ascii_lowercase();
    let multipart = kind == "multipart/form-data";
    if !multipart && kind != "application/x-www-form-urlencoded" {
        return Answer::throwing(format!("Content-Type \"{content_type}\" is not supported"));
    }
    let post_max_size = options.get(POST_MAX_SIZE, 0);
    if post_max_size > 0 && i64::try_from(body.len()).unwrap_or(i64::MAX) > post_max_size {
        let message = format!(
            "POST Content-Length of {} bytes exceeds the limit of {post_max_size} bytes",
            body.len()
        );
        if multipart {
            return Answer::throwing(message);
        }
        return Answer { result: pair(&Table::default(), &Table::default()), message, ..Answer::default() };
    }
    let body = if consumed { &b""[..] } else { body };
    let max_vars = options.get(MAX_INPUT_VARS, i64::try_from(input::max_input_vars()).unwrap_or(i64::MAX));
    let mut post = Table::default();
    if !multipart {
        let exceeded = register_query(body, max_vars as u64, &mut post);
        return Answer {
            result: pair(&post, &Table::default()),
            message: if exceeded { input::exceeded_message(&max_vars) } else { String::new() },
            consumed: true,
            ..Answer::default()
        };
    }
    let max_uploads = options.get(MAX_FILE_UPLOADS, i64::try_from(uploads::max_file_uploads()).unwrap_or(i64::MAX));
    let max_parts = match options.get(MAX_MULTIPART_BODY_PARTS, -1) {
        given if given >= 0 => given,
        _ => max_vars.saturating_add(max_uploads).max(0),
    };
    let limits = Limits {
        uploads: max_uploads,
        parts: usize::try_from(max_parts).unwrap_or(usize::MAX),
        fields: Some(max_vars),
        file_size: options.get(UPLOAD_MAX_FILESIZE, 0),
    };
    let mut processed = uploads::process(body, content_type, &limits, &mut uploads::spool_to_temp_file);
    let spooled = std::mem::take(&mut processed.spooled);
    // Every message throws here. php keeps the last exception, with the others behind it.
    if let Some(message) = processed.warnings.pop() {
        return Answer { spooled, consumed: true, ..Answer::throwing(message) };
    }
    register_query(processed.field_query.as_bytes(), u64::MAX, &mut post);
    Answer { result: pair(&post, &processed.files), consumed: true, spooled, ..Answer::default() }
}

/// Forgets the request's answers and removes the files they spooled.
pub(crate) fn release() {
    // SAFETY: called on the handler's thread, before or after the script runs.
    let state = unsafe { state() };
    uploads::remove_files(&std::mem::take(&mut state.spooled));
    state.answer = Answer::default();
    state.consumed = false;
    state.input_gone = false;
}

/// Reports whether a content type is `multipart/form-data`.
fn is_multipart(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split([';', ',', ' ']).next())
        .is_some_and(|kind| kind.eq_ignore_ascii_case("multipart/form-data"))
}

/// Answers a read of `php://input`, and returns whether there is nothing left for it to see:
/// a multipart body goes straight to its parser, for a `POST` request or `request_parse_body()`,
/// and is never buffered. A body read here is gone for a later `request_parse_body()`.
pub(crate) fn read_input() -> bool {
    let content_type = crate::request_state::request_header_owned("content-type");
    let (method, _) = crate::request_state::method_and_body();
    // SAFETY: called on the handler's thread, with no other reference to the state.
    let state = unsafe { state() };
    if state.input_gone || (method == b"POST" && is_multipart(content_type.as_deref())) {
        return true;
    }
    state.consumed = true;
    false
}

/// Records one option of the next call; a negative `index` forgets those of the previous one.
///
/// # Safety
/// Must be called from the compiled handler, on its own thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_parse_body_option(index: i64, value: i64) {
    let options = &mut state().options;
    match usize::try_from(index) {
        Ok(index) => {
            if let Some(slot) = options.values.get_mut(index) {
                *slot = Some(value);
            }
        }
        Err(_) => *options = Options::default(),
    }
}

/// Reads the body with the recorded options and returns whether the message must be thrown.
///
/// # Safety
/// Must be called from the compiled handler, on its own thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_parse_body() -> i64 {
    let content_type = crate::request_state::request_header_owned("content-type").filter(|value| !value.is_empty());
    let (method, body) = crate::request_state::method_and_body();
    let state = state();
    let consumed = state.consumed || method == b"POST";
    // The decoded fields live outside the PHP heap, so memory_limit is charged for them: the
    // body they come from while they are decoded, then the answer while it is held.
    let decoding = Charge::new(if consumed { 0 } else { body.len() });
    let mut answer = answer(content_type.as_deref(), body, consumed, state.options);
    drop(decoding);
    answer.charge = Charge::new(answer.result.len() + answer.message.len());
    if !consumed && answer.consumed {
        state.input_gone = is_multipart(content_type.as_deref());
    }
    state.consumed |= answer.consumed;
    state.spooled.append(&mut answer.spooled);
    state.answer = answer;
    i64::from(state.answer.thrown)
}

/// Returns the bytes of the last answer: its message for `part` zero, its result otherwise.
unsafe fn answer_part(part: i64) -> &'static [u8] {
    let answer = &state().answer;
    if part == 0 { answer.message.as_bytes() } else { &answer.result }
}

/// Returns the address of one part of the last answer, valid until the next call.
///
/// # Safety
/// Must be called from the compiled handler, on its own thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_parse_body_ptr(part: i64) -> *const u8 {
    answer_part(part).as_ptr()
}

/// Returns the length of one part of the last answer.
///
/// # Safety
/// Must be called from the compiled handler, on its own thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_parse_body_len(part: i64) -> i64 {
    answer_part(part).len() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORM: Option<&str> = Some("application/x-www-form-urlencoded; charset=UTF-8");
    const MULTIPART: Option<&str> = Some("multipart/form-data; boundary=B");

    /// Builds options from `(index, value)` pairs.
    fn options(given: &[(usize, i64)]) -> Options {
        let mut options = Options::default();
        for (index, value) in given {
            options.values[*index] = Some(*value);
        }
        options
    }

    /// Returns `(message, thrown, result)` of a call and removes its files.
    fn call(content_type: Option<&str>, body: &str, given: &[(usize, i64)]) -> (String, bool, String) {
        let answer = answer(content_type, body.as_bytes(), false, options(given));
        uploads::remove_files(&answer.spooled);
        (answer.message, answer.thrown, String::from_utf8_lossy(&answer.result).into_owned())
    }

    /// A urlencoded body keeps php's array rules, and one variable past the limit with a warning.
    #[test]
    fn urlencoded_bodies_warn() {
        let (message, thrown, result) = call(FORM, "a+b=%31&c[]=x&c[]=y&", &[]);
        assert_eq!((message.as_str(), thrown), ("", false));
        assert_eq!(result, r#"a:2:{i:0;a:2:{s:3:"a_b";s:1:"1";s:1:"c";a:2:{i:0;s:1:"x";i:1;s:1:"y";}}i:1;a:0:{}}"#);
        let (message, thrown, result) = call(FORM, "a=1&b=2&c=3", &[(MAX_INPUT_VARS, 1)]);
        assert!(message.starts_with("Input variables exceeded 1. ") && !thrown);
        assert!(result.contains("\"b\"") && !result.contains("\"c\""), "{result}");
        let (message, thrown, result) = call(FORM, "a=1", &[(POST_MAX_SIZE, 2)]);
        assert_eq!(message, "POST Content-Length of 3 bytes exceeds the limit of 2 bytes");
        assert_eq!((thrown, result.as_str()), (false, "a:2:{i:0;a:0:{}i:1;a:0:{}}"));
    }

    /// A multipart body throws, and a negative limit drops what it bounds in silence.
    #[test]
    fn multipart_bodies_throw() {
        let field = |name: &str| format!("--B\r\nContent-Disposition: form-data; {name}\r\n\r\nx\r\n");
        let body = format!("{}{}--B--\r\n", field("name=a"), field("name=f; filename=g"));
        for (given, expected) in [
            (vec![(MAX_INPUT_VARS, 0)], "Input variables exceeded 0. To increase the limit change max_input_vars in php.ini."),
            (vec![(MAX_FILE_UPLOADS, 0)], "Maximum number of allowable file uploads has been exceeded"),
            (vec![(MAX_MULTIPART_BODY_PARTS, 1)], "Multipart body parts limit exceeded 1. To increase the limit change max_multipart_body_parts in php.ini."),
        ] {
            assert_eq!(call(MULTIPART, &body, &given), (expected.to_string(), true, String::new()));
        }
        let (message, _, result) = call(MULTIPART, &body, &[(MAX_FILE_UPLOADS, -1)]);
        assert_eq!((message.as_str(), result.as_str()), ("", r#"a:2:{i:0;a:1:{s:1:"a";s:1:"x";}i:1;a:0:{}}"#));
        let (_, _, result) = call(MULTIPART, &body, &[(UPLOAD_MAX_FILESIZE, 1)]);
        assert!(result.contains(r#"s:5:"error";i:0;s:4:"size";i:1;"#), "{result}");
    }

    /// A body already read gives two empty arrays, but the checks before it still run.
    #[test]
    fn a_body_is_read_once() {
        let empty = b"a:2:{i:0;a:0:{}i:1;a:0:{}}";
        assert_eq!(answer(FORM, b"a=1", true, Options::default()).result, empty);
        assert_eq!(answer(MULTIPART, b"--B", true, Options::default()).result, empty);
        assert!(answer(Some("multipart/form-data"), b"", true, Options::default()).thrown);
        assert!(answer(None, b"", true, Options::default()).thrown);
    }
}

//! Purpose:
//! The stable, panic-free C ABI of the `elephc_readline` bridge: one entry point per
//! step of `readline()`, the callback interface, completion, history and
//! `readline_info()`, plus the exit hook that gives the terminal back.
//!
//! Called from:
//! - Compiled PHP programs through the `extern "elephc_readline"` declarations of the
//!   compiler's readline prelude (`src/readline_prelude`), and the exit sequence the
//!   compiler emits when the prelude is linked (`elephc_readline_exit_hook`).
//!
//! Key details:
//! - Strings cross with an explicit byte length. Returned bytes live in a thread-local
//!   buffer until the next call on the same thread; the prelude copies them out
//!   immediately with `elephc_readline_out_ptr()`.
//! - PHP code never runs inside a bridge call: completion and line handlers are
//!   reported as events (`crate::session::EVENT_*`) and the prelude calls back with
//!   the answer, so no state borrow is held across PHP code.
//! - Variable codes are `crate::vars::Var`'s numbering; unknown codes read as 0 or
//!   the empty string and ignore writes.

use std::cell::RefCell;
use std::ffi::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::session::{State, EVENT_EOF, EVENT_NONE};
use crate::term;
use crate::vars::Var;

thread_local! {
    /// The readline state of the program's main thread.
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// The byte string returned by the last call on this thread.
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Runs `body`, returning `fallback` instead of unwinding across the C ABI.
fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// Runs `body` on this thread's state; `fallback` on a panic or a re-entrant call.
fn with_state<T: Copy>(fallback: T, body: impl FnOnce(&mut State) -> T) -> T {
    guard(fallback, || {
        STATE.with(|state| match state.try_borrow_mut() {
            Ok(mut state) => body(&mut state),
            Err(_) => fallback,
        })
    })
}

/// Stores `bytes` as this thread's returned byte string and returns its length.
fn set_out(bytes: &[u8]) -> i64 {
    OUT.with(|out| {
        let mut out = out.borrow_mut();
        out.clear();
        out.extend_from_slice(bytes);
        out.len() as i64
    })
}

/// Borrows `len` bytes at `pointer` as a slice; null or a negative length is empty.
///
/// # Safety
///
/// `pointer` must be null or valid for `len` bytes for the duration of the call.
unsafe fn bytes<'a>(pointer: *const c_char, len: i64) -> &'a [u8] {
    if pointer.is_null() || len <= 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), len as usize) }
}

/// Returns the address of this thread's output buffer.
#[no_mangle]
pub extern "C" fn elephc_readline_out_ptr() -> *const u8 {
    OUT.with(|out| out.borrow().as_ptr())
}

/// Returns the length of this thread's output buffer.
#[no_mangle]
pub extern "C" fn elephc_readline_out_len() -> i64 {
    OUT.with(|out| out.borrow().len() as i64)
}

/// Starts `readline()`: resets the line variables and shows `prompt`.
///
/// # Safety
///
/// `prompt` must be valid for `prompt_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_begin(prompt: *const c_char, prompt_len: i64) -> i64 {
    let prompt = unsafe { bytes(prompt, prompt_len) };
    with_state(0, |state| {
        state.begin(prompt);
        0
    })
}

/// Runs `readline()` until a line is ready (1), input ended (2), or the completion
/// callback must run (3).
#[no_mangle]
pub extern "C" fn elephc_readline_step() -> i64 {
    with_state(EVENT_EOF, State::step)
}

/// Copies the last finished line to the output buffer and returns its length.
#[no_mangle]
pub extern "C" fn elephc_readline_line() -> i64 {
    with_state(0, |state| set_out(state.accepted()))
}

/// Copies the word being completed to the output buffer and returns its length.
#[no_mangle]
pub extern "C" fn elephc_readline_completion_word() -> i64 {
    with_state(0, |state| {
        let word = state.completion().map(|request| request.word.clone()).unwrap_or_default();
        set_out(&word)
    })
}

/// Returns the byte offset where the word being completed starts.
#[no_mangle]
pub extern "C" fn elephc_readline_completion_start() -> i64 {
    with_state(0, |state| state.completion().map_or(0, |request| request.start as i64))
}

/// Returns the byte offset where the word being completed ends (the cursor).
#[no_mangle]
pub extern "C" fn elephc_readline_completion_end() -> i64 {
    with_state(0, |state| state.completion().map_or(0, |request| request.end as i64))
}

/// Adds one candidate from the array the completion callback returned.
///
/// # Safety
///
/// `candidate` must be valid for `candidate_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_completion_add(candidate: *const c_char, candidate_len: i64) -> i64 {
    let candidate = unsafe { bytes(candidate, candidate_len) };
    with_state(0, |state| {
        state.completion_add(candidate);
        0
    })
}

/// Applies the completion callback's answer (`is_array` 0: not an array) and returns
/// the next event, `0` when the line goes on.
#[no_mangle]
pub extern "C" fn elephc_readline_completion_finish(is_array: i64) -> i64 {
    with_state(EVENT_NONE, |state| state.completion_finish(is_array != 0))
}

/// Records that a PHP completion function is registered.
#[no_mangle]
pub extern "C" fn elephc_readline_set_completion_function() -> i64 {
    with_state(0, |state| {
        state.has_completion_function = true;
        1
    })
}

/// Appends a history entry.
///
/// # Safety
///
/// `line` must be valid for `line_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_add_history(line: *const c_char, line_len: i64) -> i64 {
    let line = unsafe { bytes(line, line_len) };
    with_state(0, |state| {
        state.history.add(line);
        1
    })
}

/// Removes every history entry.
#[no_mangle]
pub extern "C" fn elephc_readline_clear_history() -> i64 {
    with_state(0, |state| {
        state.history.clear();
        1
    })
}

/// Returns the number of history entries.
#[no_mangle]
pub extern "C" fn elephc_readline_history_count() -> i64 {
    with_state(0, |state| state.history.len() as i64)
}

/// Copies history entry `index` to the output buffer and returns its length.
#[no_mangle]
pub extern "C" fn elephc_readline_history_entry(index: i64) -> i64 {
    with_state(0, |state| {
        let entry = usize::try_from(index).ok().and_then(|index| state.history.get(index));
        set_out(entry.unwrap_or_default())
    })
}

/// `readline_read_history()`: appends the entries of `path` (`has_path` 0: the
/// default file). Returns 1 on success, 0 on failure.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_read_history(path: *const c_char, path_len: i64, has_path: i64) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_state(0, |state| {
        let path = (has_path != 0).then_some(path);
        i64::from(state.history.read_file(path).is_ok())
    })
}

/// `readline_write_history()`: writes every entry to `path` (`has_path` 0: the
/// default file). Returns 1 on success, 0 on failure.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_write_history(path: *const c_char, path_len: i64, has_path: i64) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_state(0, |state| {
        let path = (has_path != 0).then_some(path);
        i64::from(state.history.write_file(path).is_ok())
    })
}

/// Reads an integer or boolean `readline_info()` variable.
#[no_mangle]
pub extern "C" fn elephc_readline_info_int(code: i64) -> i64 {
    with_state(0, |state| Var::from_code(code).map_or(0, |var| state.vars.get_int(var)))
}

/// Copies a string `readline_info()` variable to the output buffer and returns its
/// length.
#[no_mangle]
pub extern "C" fn elephc_readline_info_string(code: i64) -> i64 {
    with_state(0, |state| {
        let value = Var::from_code(code).map(|var| state.vars.get_string(var)).unwrap_or_default();
        set_out(&value)
    })
}

/// Sets an integer or boolean `readline_info()` variable.
#[no_mangle]
pub extern "C" fn elephc_readline_info_set_int(code: i64, value: i64) -> i64 {
    with_state(0, |state| {
        if let Some(var) = Var::from_code(code) {
            state.vars.set_int(var, value);
        }
        0
    })
}

/// Sets a string `readline_info()` variable.
///
/// # Safety
///
/// `value` must be valid for `value_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_info_set_string(code: i64, value: *const c_char, value_len: i64) -> i64 {
    let value = unsafe { bytes(value, value_len) };
    with_state(0, |state| {
        if let Some(var) = Var::from_code(code) {
            state.vars.set_string(var, value);
        }
        0
    })
}

/// `readline_callback_handler_install()`: starts the callback interface under
/// `prompt`.
///
/// # Safety
///
/// `prompt` must be valid for `prompt_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_readline_callback_install(prompt: *const c_char, prompt_len: i64) -> i64 {
    let prompt = unsafe { bytes(prompt, prompt_len) };
    with_state(0, |state| {
        state.callback_install(prompt);
        1
    })
}

/// `readline_callback_read_char()`: reads one byte and returns the event it caused.
#[no_mangle]
pub extern "C" fn elephc_readline_callback_read() -> i64 {
    with_state(EVENT_NONE, State::callback_read)
}

/// Starts the next callback line after the PHP handler ran.
#[no_mangle]
pub extern "C" fn elephc_readline_callback_after() -> i64 {
    with_state(0, |state| {
        state.callback_after();
        0
    })
}

/// `readline_callback_handler_remove()`: returns 1 when a handler was installed.
#[no_mangle]
pub extern "C" fn elephc_readline_callback_remove() -> i64 {
    with_state(0, |state| i64::from(state.callback_remove()))
}

/// Returns 1 while a callback handler is installed.
#[no_mangle]
pub extern "C" fn elephc_readline_callback_installed() -> i64 {
    with_state(0, |state| i64::from(state.callback_installed()))
}

/// `readline_redisplay()`.
#[no_mangle]
pub extern "C" fn elephc_readline_redisplay() -> i64 {
    with_state(0, |state| {
        state.redisplay();
        0
    })
}

/// `readline_on_new_line()`.
#[no_mangle]
pub extern "C" fn elephc_readline_on_new_line() -> i64 {
    with_state(0, |state| {
        state.on_new_line();
        0
    })
}

/// Gives the terminal back when the program exits during a line, as php-src's
/// request shutdown does by removing the callback handler.
#[no_mangle]
pub extern "C" fn elephc_readline_exit_hook() {
    guard((), || term::leave_raw(false));
}

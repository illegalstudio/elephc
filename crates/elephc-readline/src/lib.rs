//! Purpose:
//! The `elephc_readline` bridge: a line editor, history list and completion engine
//! that reproduce what PHP's `ext/readline` exposes from GNU Readline, linked into
//! compiled programs that call `readline*` functions.
//!
//! Called from:
//! - Compiled PHP programs through the `elephc_readline_*` entry points (`crate::abi`),
//!   declared by the compiler's readline prelude as `extern "elephc_readline"` functions.
//! - `cargo test -p elephc-readline`.
//!
//! Key details:
//! - `term` owns the terminal (raw mode, size, signals), `keys` decodes input bytes,
//!   `text` measures and moves over UTF-8 text, `render` draws the line, `editor`
//!   holds GNU's emacs-mode commands, `complete` the completion rules, `history` the
//!   history list and file, `vars` the `readline_info()` variables, and `session` runs
//!   lines for `readline()` and the callback interface.
//! - The bridge never calls PHP: completion and line callbacks are events the prelude
//!   handles between bridge calls.
//! - Redirected input is not edited: the prompt is printed and the line read as is.

mod abi;
mod complete;
mod editor;
mod history;
mod keys;
mod render;
mod session;
mod term;
mod text;
mod undo;
mod vars;

pub use abi::*;

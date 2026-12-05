//! Purpose:
//! Forwards eval calls of the `ext/readline` surface to the host's compiled readline
//! prelude.
//!
//! Called from:
//! - Eval source-call dispatch, declarative builtin hooks, and dynamic-callable dispatch.
//!
//! Key details:
//! - No line editor is linked into Magician itself. Every home forwards to the host
//!   function the compiled prelude registered, so eval code shares the native program's
//!   history list, completion function and callback handler.
//! - A host that did not inject the readline prelude (`--with-readline`, or a compiled
//!   readline use) has no registered function. `readline()` then reads a plain line from
//!   stdin, as it did before the bridge existed; the other functions raise PHP's catchable
//!   `Error: Call to undefined function readline_*()`.

use super::super::*;

mod dispatch;
mod readline;
mod readline_info;
mod readline_add_history;
mod readline_clear_history;
mod readline_list_history;
mod readline_read_history;
mod readline_write_history;
mod readline_completion_function;
mod readline_callback_handler_install;
mod readline_callback_read_char;
mod readline_callback_handler_remove;
mod readline_redisplay;
mod readline_on_new_line;

pub(in crate::interpreter) use dispatch::*;

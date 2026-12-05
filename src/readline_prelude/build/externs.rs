//! Purpose:
//! The `extern "elephc_readline"` block of the readline prelude: one declaration per
//! bridge export.
//!
//! Called from:
//! - `crate::readline_prelude::build::readline_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::readline_prelude::fragments`; the
//!   oracle test compares both node by node, and a structural test compares the names
//!   with the bridge's `abi.rs`.
//! - Strings cross as pointer and length, integers as `i64`; a string result is a
//!   length into the bridge's output buffer, read back with `elephc_readline_out_ptr`.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `elephc_readline_out_ptr`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_out_ptr() -> Stmt {
    extern_fn("elephc_readline_out_ptr", "elephc_readline")
        .returns(CType::Ptr)
        .build()
}

/// Builds `elephc_readline_out_len`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_out_len() -> Stmt {
    extern_fn("elephc_readline_out_len", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_begin`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_begin() -> Stmt {
    extern_fn("elephc_readline_begin", "elephc_readline")
        .param("prompt", CType::Str)
        .param("prompt_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_step`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_step() -> Stmt {
    extern_fn("elephc_readline_step", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_line`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_line() -> Stmt {
    extern_fn("elephc_readline_line", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_completion_word`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_completion_word() -> Stmt {
    extern_fn("elephc_readline_completion_word", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_completion_start`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_completion_start() -> Stmt {
    extern_fn("elephc_readline_completion_start", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_completion_end`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_completion_end() -> Stmt {
    extern_fn("elephc_readline_completion_end", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_completion_add`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_completion_add() -> Stmt {
    extern_fn("elephc_readline_completion_add", "elephc_readline")
        .param("candidate", CType::Str)
        .param("candidate_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_completion_finish`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_completion_finish() -> Stmt {
    extern_fn("elephc_readline_completion_finish", "elephc_readline")
        .param("is_array", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_set_completion_function`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_set_completion_function() -> Stmt {
    extern_fn("elephc_readline_set_completion_function", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_add_history`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_add_history() -> Stmt {
    extern_fn("elephc_readline_add_history", "elephc_readline")
        .param("line", CType::Str)
        .param("line_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_clear_history`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_clear_history() -> Stmt {
    extern_fn("elephc_readline_clear_history", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_history_count`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_history_count() -> Stmt {
    extern_fn("elephc_readline_history_count", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_history_entry`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_history_entry() -> Stmt {
    extern_fn("elephc_readline_history_entry", "elephc_readline")
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_read_history`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_read_history() -> Stmt {
    extern_fn("elephc_readline_read_history", "elephc_readline")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("has_path", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_write_history`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_write_history() -> Stmt {
    extern_fn("elephc_readline_write_history", "elephc_readline")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("has_path", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_info_int`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_info_int() -> Stmt {
    extern_fn("elephc_readline_info_int", "elephc_readline")
        .param("code", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_info_string`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_info_string() -> Stmt {
    extern_fn("elephc_readline_info_string", "elephc_readline")
        .param("code", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_info_set_int`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_info_set_int() -> Stmt {
    extern_fn("elephc_readline_info_set_int", "elephc_readline")
        .param("code", CType::Int)
        .param("value", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_info_set_string`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_info_set_string() -> Stmt {
    extern_fn("elephc_readline_info_set_string", "elephc_readline")
        .param("code", CType::Int)
        .param("value", CType::Str)
        .param("value_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_callback_install`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_callback_install() -> Stmt {
    extern_fn("elephc_readline_callback_install", "elephc_readline")
        .param("prompt", CType::Str)
        .param("prompt_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_callback_read`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_callback_read() -> Stmt {
    extern_fn("elephc_readline_callback_read", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_callback_after`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_callback_after() -> Stmt {
    extern_fn("elephc_readline_callback_after", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_callback_remove`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_callback_remove() -> Stmt {
    extern_fn("elephc_readline_callback_remove", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_callback_installed`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_callback_installed() -> Stmt {
    extern_fn("elephc_readline_callback_installed", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_redisplay`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_redisplay() -> Stmt {
    extern_fn("elephc_readline_redisplay", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_on_new_line`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_on_new_line() -> Stmt {
    extern_fn("elephc_readline_on_new_line", "elephc_readline")
        .returns(CType::Int)
        .build()
}

/// Builds `elephc_readline_exit_hook`, transcribed from the PHP form.
pub(super) fn decl_extern_elephc_readline_exit_hook() -> Stmt {
    extern_fn("elephc_readline_exit_hook", "elephc_readline")
        .returns(CType::Void)
        .build()
}

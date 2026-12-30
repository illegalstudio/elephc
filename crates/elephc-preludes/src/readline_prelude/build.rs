//! Purpose:
//! Builds the readline prelude as AST (the `extern "elephc_readline"` block, the
//! internal helpers and the 13 `readline*` functions) so the PHP surface compiles
//! through the ordinary function pipeline without tokenizing PHP text at injection time.
//!
//! Called from:
//! - `crate::readline_prelude::inject_if_used`, before name resolution.
//!
//! Key details:
//! - TRANSCRIBED, not rewritten: every declaration below was generated from the parse of
//!   the PHP form in `crate::readline_prelude::fragments` by `synthetic_class::transcribe`,
//!   and `readline_prelude::oracle_tests::built_declarations_match_the_php` compares the
//!   built AST against that parse node by node. Edit the shape here only with that
//!   comparison in hand.
//! - One helper per declaration, never one expression for the whole surface: a prelude
//!   built as a single nested builder expression overflows the stack.
//! - Declaration order follows the PHP source (externs, internal helpers, public
//!   functions) so the oracle can zip the two programs.

mod externs;
mod functions;
mod helpers;

use elephc_chopper::syntax::parser::ast::Program;
use crate::synthetic_class::internal_declarations;

/// Builds the whole readline surface, one declaration per helper.
pub fn readline_declarations() -> Program {
    internal_declarations(|| {
        vec![
            externs::decl_extern_elephc_readline_out_ptr(),
            externs::decl_extern_elephc_readline_out_len(),
            externs::decl_extern_elephc_readline_begin(),
            externs::decl_extern_elephc_readline_step(),
            externs::decl_extern_elephc_readline_line(),
            externs::decl_extern_elephc_readline_completion_word(),
            externs::decl_extern_elephc_readline_completion_start(),
            externs::decl_extern_elephc_readline_completion_end(),
            externs::decl_extern_elephc_readline_completion_add(),
            externs::decl_extern_elephc_readline_completion_finish(),
            externs::decl_extern_elephc_readline_set_completion_function(),
            externs::decl_extern_elephc_readline_add_history(),
            externs::decl_extern_elephc_readline_clear_history(),
            externs::decl_extern_elephc_readline_history_count(),
            externs::decl_extern_elephc_readline_history_entry(),
            externs::decl_extern_elephc_readline_read_history(),
            externs::decl_extern_elephc_readline_write_history(),
            externs::decl_extern_elephc_readline_info_int(),
            externs::decl_extern_elephc_readline_info_string(),
            externs::decl_extern_elephc_readline_info_set_int(),
            externs::decl_extern_elephc_readline_info_set_string(),
            externs::decl_extern_elephc_readline_callback_install(),
            externs::decl_extern_elephc_readline_callback_read(),
            externs::decl_extern_elephc_readline_callback_after(),
            externs::decl_extern_elephc_readline_callback_remove(),
            externs::decl_extern_elephc_readline_callback_installed(),
            externs::decl_extern_elephc_readline_redisplay(),
            externs::decl_extern_elephc_readline_on_new_line(),
            externs::decl_extern_elephc_readline_exit_hook(),
            helpers::decl_fn_elephc_readline_out(),
            helpers::decl_fn_elephc_readline_completer(),
            helpers::decl_fn_elephc_readline_handler(),
            helpers::decl_fn_elephc_readline_pending(),
            helpers::decl_fn_elephc_readline_rethrow(),
            helpers::decl_fn_elephc_readline_check_callable(),
            helpers::decl_fn_elephc_readline_complete(),
            functions::decl_fn_readline(),
            functions::decl_fn_readline_info(),
            functions::decl_fn_readline_add_history(),
            functions::decl_fn_readline_clear_history(),
            functions::decl_fn_readline_list_history(),
            functions::decl_fn_readline_read_history(),
            functions::decl_fn_readline_write_history(),
            functions::decl_fn_readline_completion_function(),
            functions::decl_fn_readline_callback_handler_install(),
            functions::decl_fn_readline_callback_read_char(),
            functions::decl_fn_readline_callback_handler_remove(),
            functions::decl_fn_readline_redisplay(),
            functions::decl_fn_readline_on_new_line(),
        ]
    })
}

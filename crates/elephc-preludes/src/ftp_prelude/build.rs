//! Purpose:
//! Builds the ftp prelude as AST (the `extern "elephc_ftp"` block, the session owner,
//! `FTP\Connection`, the internal helpers and the 36 `ftp_*` functions) so the PHP
//! surface compiles through the ordinary class/function pipeline without tokenizing PHP
//! text at injection time.
//!
//! Called from:
//! - `crate::ftp_prelude::inject_if_used`, before name resolution.
//!
//! Key details:
//! - TRANSCRIBED, not rewritten: every declaration below was generated from the parse of
//!   the PHP form in `crate::ftp_prelude::fragments` by `synthetic_class::transcribe`, and
//!   `ftp_prelude::oracle_tests::built_declarations_match_the_php` compares the built AST
//!   against that parse node by node. Edit the shape here only with that comparison in
//!   hand.
//! - One helper per declaration, never one expression for the whole surface: a prelude
//!   built as a single nested builder expression overflows the stack.
//! - Declaration order follows the PHP source (externs, classes, internal helpers,
//!   public functions) so the oracle can zip the two programs.

mod classes;
mod externs;
mod functions;
mod helpers;
mod transfer_functions;
mod transfers;

use elephc_chopper::syntax::parser::ast::{Program, Stmt, StmtKind};
use elephc_chopper::syntax::span::Span;
use crate::synthetic_class::internal_declarations;

/// Builds the whole ftp surface, one declaration per helper.
pub fn ftp_declarations() -> Program {
    let mut declarations = internal_declarations(|| {
        vec![
            externs::decl_extern_elephc_ftp_connect(),
            externs::decl_extern_elephc_ftp_close(),
            externs::decl_extern_elephc_ftp_quit(),
            externs::decl_extern_elephc_ftp_login(),
            externs::decl_extern_elephc_ftp_pwd(),
            externs::decl_extern_elephc_ftp_cdup(),
            externs::decl_extern_elephc_ftp_chdir(),
            externs::decl_extern_elephc_ftp_exec(),
            externs::decl_extern_elephc_ftp_raw(),
            externs::decl_extern_elephc_ftp_mkdir(),
            externs::decl_extern_elephc_ftp_rmdir(),
            externs::decl_extern_elephc_ftp_chmod(),
            externs::decl_extern_elephc_ftp_alloc(),
            externs::decl_extern_elephc_ftp_list(),
            externs::decl_extern_elephc_ftp_list_item(),
            externs::decl_extern_elephc_ftp_systype(),
            externs::decl_extern_elephc_ftp_pasv(),
            externs::decl_extern_elephc_ftp_size(),
            externs::decl_extern_elephc_ftp_mdtm(),
            externs::decl_extern_elephc_ftp_rename(),
            externs::decl_extern_elephc_ftp_delete(),
            externs::decl_extern_elephc_ftp_site(),
            externs::decl_extern_elephc_ftp_state(),
            externs::decl_extern_elephc_ftp_set_option(),
            externs::decl_extern_elephc_ftp_response(),
            externs::decl_extern_elephc_ftp_get_open(),
            externs::decl_extern_elephc_ftp_get_read(),
            externs::decl_extern_elephc_ftp_get_close(),
            externs::decl_extern_elephc_ftp_transfer_bail(),
            externs::decl_extern_elephc_ftp_put_open(),
            externs::decl_extern_elephc_ftp_data_send(),
            externs::decl_extern_elephc_ftp_put_close(),
            externs::decl_extern_elephc_ftp_nb_get_open(),
            externs::decl_extern_elephc_ftp_nb_read_step(),
            externs::decl_extern_elephc_ftp_nb_read_commit(),
            externs::decl_extern_elephc_ftp_nb_read_finish(),
            externs::decl_extern_elephc_ftp_nb_put_open(),
            externs::decl_extern_elephc_ftp_nb_write_begin(),
            externs::decl_extern_elephc_ftp_nb_write_end(),
            externs::decl_extern_elephc_ftp_unlink(),
            externs::decl_extern_elephc_ftp_open_error(),
            externs::decl_extern_elephc_ftp_out_ptr(),
            externs::decl_extern_elephc_ftp_out_len(),
            externs::decl_extern_elephc_ftp_warning_next(),
            externs::decl_extern_elephc_ftp_warnings_clear(),
            externs::decl_extern_elephc_stream_path_has_user_wrapper(),
            externs::decl_extern_elephc_runtime_has_warning_handler(),
            classes::decl_class_elephc_ftp_session(),
            classes::decl_namespace_ftp(),
            helpers::decl_fn_elephc_ftp_out(),
            helpers::decl_fn_elephc_ftp_warnings(),
            helpers::decl_fn_elephc_ftp_reply_warning(),
            helpers::decl_fn_elephc_ftp_finish_local_transfer(),
            helpers::decl_fn_elephc_ftp_result(),
            helpers::decl_fn_elephc_ftp_string_result(),
            helpers::decl_fn_elephc_ftp_type_name(),
            helpers::decl_fn_elephc_ftp_connection(),
            helpers::decl_fn_elephc_ftp_live_session(),
            helpers::decl_fn_elephc_ftp_handle(),
            helpers::decl_fn_elephc_ftp_path(),
            helpers::decl_fn_elephc_ftp_mode(),
            helpers::decl_fn_elephc_ftp_stream(),
            helpers::decl_fn_elephc_ftp_open_local(),
            helpers::decl_fn_elephc_ftp_lines(),
            helpers::decl_fn_elephc_ftp_mlsd_line(),
            helpers::decl_fn_elephc_ftp_open(),
            helpers::decl_fn_elephc_ftp_shutdown(),
            transfers::decl_fn_elephc_ftp_seek_download(),
            transfers::decl_fn_elephc_ftp_seek_upload(),
            transfers::decl_fn_elephc_ftp_open_download(),
            transfers::decl_fn_elephc_ftp_download(),
            transfers::decl_fn_elephc_ftp_send_stream(),
            transfers::decl_fn_elephc_ftp_upload(),
            transfers::decl_fn_elephc_ftp_nb_read(),
            transfers::decl_fn_elephc_ftp_nb_download(),
            transfers::decl_fn_elephc_ftp_nb_write(),
            transfers::decl_fn_elephc_ftp_nb_upload(),
            transfers::decl_fn_elephc_ftp_nb_busy(),
            functions::decl_fn_ftp_connect(),
            functions::decl_fn_ftp_ssl_connect(),
            functions::decl_fn_ftp_login(),
            functions::decl_fn_ftp_pwd(),
            functions::decl_fn_ftp_cdup(),
            functions::decl_fn_ftp_chdir(),
            functions::decl_fn_ftp_exec(),
            functions::decl_fn_ftp_raw(),
            functions::decl_fn_ftp_mkdir(),
            functions::decl_fn_ftp_rmdir(),
            functions::decl_fn_ftp_chmod(),
            functions::decl_fn_ftp_alloc(),
            functions::decl_fn_ftp_nlist(),
            functions::decl_fn_ftp_rawlist(),
            functions::decl_fn_ftp_mlsd(),
            functions::decl_fn_ftp_systype(),
            transfer_functions::decl_fn_ftp_fget(),
            transfer_functions::decl_fn_ftp_nb_fget(),
            functions::decl_fn_ftp_pasv(),
            transfer_functions::decl_fn_ftp_get(),
            transfer_functions::decl_fn_ftp_nb_get(),
            transfer_functions::decl_fn_ftp_nb_continue(),
            transfer_functions::decl_fn_ftp_fput(),
            transfer_functions::decl_fn_ftp_nb_fput(),
            transfer_functions::decl_fn_ftp_put(),
            transfer_functions::decl_fn_ftp_append(),
            transfer_functions::decl_fn_ftp_nb_put(),
            functions::decl_fn_ftp_size(),
            functions::decl_fn_ftp_mdtm(),
            functions::decl_fn_ftp_rename(),
            functions::decl_fn_ftp_delete(),
            functions::decl_fn_ftp_site(),
            functions::decl_fn_ftp_close(),
            functions::decl_fn_ftp_quit(),
            functions::decl_fn_ftp_set_option(),
            functions::decl_fn_ftp_get_option(),
        ]
    });
    for stmt in &mut declarations {
        mark_synthetic(stmt);
    }
    declarations
}

/// Gives a built declaration, and the members of a class, a synthetic non-zero span.
///
/// The builders create nodes with `Span::dummy()`. Type resolution reads
/// `span.line != 0` to tell a PHP-surface `array` (packed or hash) from an internal raw
/// packed-array ABI, so every declaration needs a synthetic span before checking. A
/// namespace block is entered so the class inside it is marked too. The oracle strips
/// spans and is unaffected.
fn mark_synthetic(stmt: &mut Stmt) {
    let span = Span::synthetic();
    match &mut stmt.kind {
        StmtKind::FunctionDecl { .. } | StmtKind::ExternFunctionDecl { .. } => {
            stmt.span = span;
        }
        StmtKind::ClassDecl {
            properties,
            methods,
            constants,
            ..
        } => {
            stmt.span = span;
            for property in properties {
                property.span = span;
            }
            for method in methods {
                method.span = span;
            }
            for constant in constants {
                constant.span = span;
            }
        }
        StmtKind::NamespaceBlock { body, .. } => {
            stmt.span = span;
            for inner in body {
                mark_synthetic(inner);
            }
        }
        _ => {}
    }
}

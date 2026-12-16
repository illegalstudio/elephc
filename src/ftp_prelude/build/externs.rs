//! Purpose:
//! The `extern "elephc_ftp"` block of the ftp prelude: one declaration per C-ABI entry
//! point of the `elephc-ftp` bridge crate.
//!
//! Called from:
//! - `crate::ftp_prelude::build::ftp_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Declaring these externs is what links `libelephc_ftp.a`. Every integer crosses the
//!   boundary as `int` (C `i64`), and a string argument is passed with its byte length.
//! - The signatures must match `crates/elephc-ftp/src/abi.rs`.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Declares the bridge extern `elephc_ftp_connect`.
pub(super) fn decl_extern_elephc_ftp_connect() -> Stmt {
    extern_fn("elephc_ftp_connect", "elephc_ftp")
        .param("host", CType::Str)
        .param("host_len", CType::Int)
        .param("port", CType::Int)
        .param("timeout", CType::Int)
        .param("ssl", CType::Int)
        .param("php_version", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_close`.
pub(super) fn decl_extern_elephc_ftp_close() -> Stmt {
    extern_fn("elephc_ftp_close", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Declares the bridge extern `elephc_ftp_quit`.
pub(super) fn decl_extern_elephc_ftp_quit() -> Stmt {
    extern_fn("elephc_ftp_quit", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_login`.
pub(super) fn decl_extern_elephc_ftp_login() -> Stmt {
    extern_fn("elephc_ftp_login", "elephc_ftp")
        .param("handle", CType::Int)
        .param("user", CType::Str)
        .param("user_len", CType::Int)
        .param("pass", CType::Str)
        .param("pass_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_pwd`.
pub(super) fn decl_extern_elephc_ftp_pwd() -> Stmt {
    extern_fn("elephc_ftp_pwd", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_cdup`.
pub(super) fn decl_extern_elephc_ftp_cdup() -> Stmt {
    extern_fn("elephc_ftp_cdup", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_chdir`.
pub(super) fn decl_extern_elephc_ftp_chdir() -> Stmt {
    extern_fn("elephc_ftp_chdir", "elephc_ftp")
        .param("handle", CType::Int)
        .param("dir", CType::Str)
        .param("dir_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_exec`.
pub(super) fn decl_extern_elephc_ftp_exec() -> Stmt {
    extern_fn("elephc_ftp_exec", "elephc_ftp")
        .param("handle", CType::Int)
        .param("cmd", CType::Str)
        .param("cmd_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_raw`.
pub(super) fn decl_extern_elephc_ftp_raw() -> Stmt {
    extern_fn("elephc_ftp_raw", "elephc_ftp")
        .param("handle", CType::Int)
        .param("cmd", CType::Str)
        .param("cmd_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_mkdir`.
pub(super) fn decl_extern_elephc_ftp_mkdir() -> Stmt {
    extern_fn("elephc_ftp_mkdir", "elephc_ftp")
        .param("handle", CType::Int)
        .param("dir", CType::Str)
        .param("dir_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_rmdir`.
pub(super) fn decl_extern_elephc_ftp_rmdir() -> Stmt {
    extern_fn("elephc_ftp_rmdir", "elephc_ftp")
        .param("handle", CType::Int)
        .param("dir", CType::Str)
        .param("dir_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_chmod`.
pub(super) fn decl_extern_elephc_ftp_chmod() -> Stmt {
    extern_fn("elephc_ftp_chmod", "elephc_ftp")
        .param("handle", CType::Int)
        .param("mode", CType::Int)
        .param("filename", CType::Str)
        .param("filename_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_alloc`.
pub(super) fn decl_extern_elephc_ftp_alloc() -> Stmt {
    extern_fn("elephc_ftp_alloc", "elephc_ftp")
        .param("handle", CType::Int)
        .param("size", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_list`.
pub(super) fn decl_extern_elephc_ftp_list() -> Stmt {
    extern_fn("elephc_ftp_list", "elephc_ftp")
        .param("handle", CType::Int)
        .param("kind", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_list_item`.
pub(super) fn decl_extern_elephc_ftp_list_item() -> Stmt {
    extern_fn("elephc_ftp_list_item", "elephc_ftp")
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_systype`.
pub(super) fn decl_extern_elephc_ftp_systype() -> Stmt {
    extern_fn("elephc_ftp_systype", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_pasv`.
pub(super) fn decl_extern_elephc_ftp_pasv() -> Stmt {
    extern_fn("elephc_ftp_pasv", "elephc_ftp")
        .param("handle", CType::Int)
        .param("enable", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_size`.
pub(super) fn decl_extern_elephc_ftp_size() -> Stmt {
    extern_fn("elephc_ftp_size", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_mdtm`.
pub(super) fn decl_extern_elephc_ftp_mdtm() -> Stmt {
    extern_fn("elephc_ftp_mdtm", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_rename`.
pub(super) fn decl_extern_elephc_ftp_rename() -> Stmt {
    extern_fn("elephc_ftp_rename", "elephc_ftp")
        .param("handle", CType::Int)
        .param("source", CType::Str)
        .param("source_len", CType::Int)
        .param("destination", CType::Str)
        .param("destination_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_delete`.
pub(super) fn decl_extern_elephc_ftp_delete() -> Stmt {
    extern_fn("elephc_ftp_delete", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_site`.
pub(super) fn decl_extern_elephc_ftp_site() -> Stmt {
    extern_fn("elephc_ftp_site", "elephc_ftp")
        .param("handle", CType::Int)
        .param("cmd", CType::Str)
        .param("cmd_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_state`.
pub(super) fn decl_extern_elephc_ftp_state() -> Stmt {
    extern_fn("elephc_ftp_state", "elephc_ftp")
        .param("handle", CType::Int)
        .param("field", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_set_option`.
pub(super) fn decl_extern_elephc_ftp_set_option() -> Stmt {
    extern_fn("elephc_ftp_set_option", "elephc_ftp")
        .param("handle", CType::Int)
        .param("field", CType::Int)
        .param("value", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Declares the bridge extern `elephc_ftp_response`.
pub(super) fn decl_extern_elephc_ftp_response() -> Stmt {
    extern_fn("elephc_ftp_response", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_get_open`.
pub(super) fn decl_extern_elephc_ftp_get_open() -> Stmt {
    extern_fn("elephc_ftp_get_open", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("transfer_type", CType::Int)
        .param("resumepos", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_get_read`.
pub(super) fn decl_extern_elephc_ftp_get_read() -> Stmt {
    extern_fn("elephc_ftp_get_read", "elephc_ftp")
        .param("handle", CType::Int)
        .param("mode", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_get_close`.
pub(super) fn decl_extern_elephc_ftp_get_close() -> Stmt {
    extern_fn("elephc_ftp_get_close", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_transfer_bail`.
pub(super) fn decl_extern_elephc_ftp_transfer_bail() -> Stmt {
    extern_fn("elephc_ftp_transfer_bail", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Declares the bridge extern `elephc_ftp_put_open`.
pub(super) fn decl_extern_elephc_ftp_put_open() -> Stmt {
    extern_fn("elephc_ftp_put_open", "elephc_ftp")
        .param("handle", CType::Int)
        .param("append", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("transfer_type", CType::Int)
        .param("startpos", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_data_send`.
pub(super) fn decl_extern_elephc_ftp_data_send() -> Stmt {
    extern_fn("elephc_ftp_data_send", "elephc_ftp")
        .param("handle", CType::Int)
        .param("data", CType::Str)
        .param("data_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_put_close`.
pub(super) fn decl_extern_elephc_ftp_put_close() -> Stmt {
    extern_fn("elephc_ftp_put_close", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_get_open`.
pub(super) fn decl_extern_elephc_ftp_nb_get_open() -> Stmt {
    extern_fn("elephc_ftp_nb_get_open", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("transfer_type", CType::Int)
        .param("resumepos", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_read_step`.
pub(super) fn decl_extern_elephc_ftp_nb_read_step() -> Stmt {
    extern_fn("elephc_ftp_nb_read_step", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_read_commit`.
pub(super) fn decl_extern_elephc_ftp_nb_read_commit() -> Stmt {
    extern_fn("elephc_ftp_nb_read_commit", "elephc_ftp")
        .param("handle", CType::Int)
        .param("written", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_read_finish`.
pub(super) fn decl_extern_elephc_ftp_nb_read_finish() -> Stmt {
    extern_fn("elephc_ftp_nb_read_finish", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_put_open`.
pub(super) fn decl_extern_elephc_ftp_nb_put_open() -> Stmt {
    extern_fn("elephc_ftp_nb_put_open", "elephc_ftp")
        .param("handle", CType::Int)
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("transfer_type", CType::Int)
        .param("startpos", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_write_begin`.
pub(super) fn decl_extern_elephc_ftp_nb_write_begin() -> Stmt {
    extern_fn("elephc_ftp_nb_write_begin", "elephc_ftp")
        .param("handle", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_nb_write_end`.
pub(super) fn decl_extern_elephc_ftp_nb_write_end() -> Stmt {
    extern_fn("elephc_ftp_nb_write_end", "elephc_ftp")
        .param("handle", CType::Int)
        .param("sent", CType::Int)
        .param("end_of_stream", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_unlink`.
pub(super) fn decl_extern_elephc_ftp_unlink() -> Stmt {
    extern_fn("elephc_ftp_unlink", "elephc_ftp")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Declares the bridge extern `elephc_ftp_open_error`.
pub(super) fn decl_extern_elephc_ftp_open_error() -> Stmt {
    extern_fn("elephc_ftp_open_error", "elephc_ftp")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .param("mode", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_out_ptr`.
pub(super) fn decl_extern_elephc_ftp_out_ptr() -> Stmt {
    extern_fn("elephc_ftp_out_ptr", "elephc_ftp")
        .returns(CType::Ptr)
        .build()
}

/// Declares the bridge extern `elephc_ftp_out_len`.
pub(super) fn decl_extern_elephc_ftp_out_len() -> Stmt {
    extern_fn("elephc_ftp_out_len", "elephc_ftp")
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_warning_next`.
pub(super) fn decl_extern_elephc_ftp_warning_next() -> Stmt {
    extern_fn("elephc_ftp_warning_next", "elephc_ftp")
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_ftp_warnings_clear`.
pub(super) fn decl_extern_elephc_ftp_warnings_clear() -> Stmt {
    extern_fn("elephc_ftp_warnings_clear", "elephc_ftp")
        .returns(CType::Void)
        .build()
}

/// Declares the runtime predicate for paths that invoke a PHP stream wrapper.
pub(super) fn decl_extern_elephc_stream_path_has_user_wrapper() -> Stmt {
    extern_fn_unbound("elephc_stream_path_has_user_wrapper")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the runtime predicate for whether an active handler covers E_WARNING.
pub(super) fn decl_extern_elephc_runtime_has_warning_handler() -> Stmt {
    extern_fn_unbound("elephc_runtime_has_warning_handler")
        .returns(CType::Int)
        .build()
}

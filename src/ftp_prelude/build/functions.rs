//! Purpose:
//! The public `ftp_*` functions of the ftp prelude that run a single command: connecting,
//! logging in, directory and file commands, listings, and options.
//!
//! Called from:
//! - `crate::ftp_prelude::build::ftp_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Parameter names, defaults and return types match the shared builtin contracts in
//!   `elephc_builtin_contract::catalog_ftp`; `builtins::parity_tests` enforces it.
//! - `$ftp` is declared `mixed` and checked by `__elephc_ftp_connection`, which raises
//!   the `TypeError` PHP words for an argument that is not an `FTP\Connection`.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `ftp_connect()`: opens a plain control connection.
pub(super) fn decl_fn_ftp_connect() -> Stmt {
    function("ftp_connect")
        .param("hostname", TypeExpr::Str)
        .param_default("port", TypeExpr::Int, e_int(21))
        .param_default("timeout", TypeExpr::Int, e_int(90))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_ftp_open", vec![e_str("ftp_connect"), e_var("hostname"), e_var("port"), e_var("timeout"), e_int(0)])),
        ])
        .build()
}

/// Builds `ftp_ssl_connect()`: opens a control connection that negotiates TLS at login.
pub(super) fn decl_fn_ftp_ssl_connect() -> Stmt {
    function("ftp_ssl_connect")
        .param("hostname", TypeExpr::Str)
        .param_default("port", TypeExpr::Int, e_int(21))
        .param_default("timeout", TypeExpr::Int, e_int(90))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_ftp_open", vec![e_str("ftp_ssl_connect"), e_var("hostname"), e_var("port"), e_var("timeout"), e_int(1)])),
        ])
        .build()
}

/// Builds `ftp_login()`: sends `USER` and `PASS`, after `AUTH TLS` on an SSL connection.
pub(super) fn decl_fn_ftp_login() -> Stmt {
    function("ftp_login")
        .param("ftp", t_mixed())
        .param("username", TypeExpr::Str)
        .param("password", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_login")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_login"), e_call("elephc_ftp_login", vec![e_var("_handle"), e_var("username"), e_call("strlen", vec![e_var("username")]), e_var("password"), e_call("strlen", vec![e_var("password")])])])),
        ])
        .build()
}

/// Builds `ftp_pwd()`: returns the current directory (`PWD`).
pub(super) fn decl_fn_ftp_pwd() -> Stmt {
    function("ftp_pwd")
        .param("ftp", t_mixed())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_pwd")])),
            s_return(e_call("__elephc_ftp_string_result", vec![e_var("_handle"), e_str("ftp_pwd"), e_call("elephc_ftp_pwd", vec![e_var("_handle")])])),
        ])
        .build()
}

/// Builds `ftp_cdup()`: changes to the parent directory (`CDUP`).
pub(super) fn decl_fn_ftp_cdup() -> Stmt {
    function("ftp_cdup")
        .param("ftp", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_cdup")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_cdup"), e_call("elephc_ftp_cdup", vec![e_var("_handle")])])),
        ])
        .build()
}

/// Builds `ftp_chdir()`: changes the current directory (`CWD`).
pub(super) fn decl_fn_ftp_chdir() -> Stmt {
    function("ftp_chdir")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_chdir")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_chdir"), e_call("elephc_ftp_chdir", vec![e_var("_handle"), e_var("directory"), e_call("strlen", vec![e_var("directory")])])])),
        ])
        .build()
}

/// Builds `ftp_exec()`: runs a command on the server (`SITE EXEC`).
pub(super) fn decl_fn_ftp_exec() -> Stmt {
    function("ftp_exec")
        .param("ftp", t_mixed())
        .param("command", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_exec")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_exec"), e_call("elephc_ftp_exec", vec![e_var("_handle"), e_var("command"), e_call("strlen", vec![e_var("command")])])])),
        ])
        .build()
}

/// Builds `ftp_raw()`: sends an arbitrary command and returns the reply lines.
pub(super) fn decl_fn_ftp_raw() -> Stmt {
    function("ftp_raw")
        .param("ftp", t_mixed())
        .param("command", TypeExpr::Str)
        .returns(t_nullable(t_array()))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_raw")])),
            s_assign("_count", e_call("elephc_ftp_raw", vec![e_var("_handle"), e_var("command"), e_call("strlen", vec![e_var("command")])])),
            s_assign("_lines", e_call("__elephc_ftp_lines", vec![e_var("_count")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_raw")])),
            s_if(
                e_binop(e_var("_count"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_lines")),
        ])
        .build()
}

/// Builds `ftp_mkdir()`: creates a directory (`MKD`) and returns its name.
pub(super) fn decl_fn_ftp_mkdir() -> Stmt {
    function("ftp_mkdir")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_mkdir")])),
            s_return(e_call("__elephc_ftp_string_result", vec![e_var("_handle"), e_str("ftp_mkdir"), e_call("elephc_ftp_mkdir", vec![e_var("_handle"), e_var("directory"), e_call("strlen", vec![e_var("directory")])])])),
        ])
        .build()
}

/// Builds `ftp_rmdir()`: removes a directory (`RMD`).
pub(super) fn decl_fn_ftp_rmdir() -> Stmt {
    function("ftp_rmdir")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_rmdir")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_rmdir"), e_call("elephc_ftp_rmdir", vec![e_var("_handle"), e_var("directory"), e_call("strlen", vec![e_var("directory")])])])),
        ])
        .build()
}

/// Builds `ftp_chmod()`: sets permissions (`SITE CHMOD`) and returns them.
pub(super) fn decl_fn_ftp_chmod() -> Stmt {
    function("ftp_chmod")
        .param("ftp", t_mixed())
        .param("permissions", TypeExpr::Int)
        .param("filename", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_chmod")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("filename"), e_str("ftp_chmod"), e_int(3), e_str("filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_chmod")])),
            s_if(
                e_not(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_chmod"), e_call("elephc_ftp_chmod", vec![e_var("_handle"), e_var("permissions"), e_var("filename"), e_call("strlen", vec![e_var("filename")])])])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("permissions")),
        ])
        .build()
}

/// Builds `ftp_alloc()`: reserves space (`ALLO`) and reports the reply through `$response`.
pub(super) fn decl_fn_ftp_alloc() -> Stmt {
    function("ftp_alloc")
        .param("ftp", t_mixed())
        .param("size", TypeExpr::Int)
        .param_by_ref_default("response", Some(t_mixed()), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_alloc")])),
            s_assign("_status", e_call("elephc_ftp_alloc", vec![e_var("_handle"), e_var("size")])),
            s_assign("_replied", e_binop(e_binop(e_var("_status"), BinOp::BitAnd, e_int(2)), BinOp::StrictEq, e_int(2))),
            s_assign("_text", e_str("")),
            s_if(
                e_var("_replied"),
                vec![
                    s_assign("_text", e_call("__elephc_ftp_out", vec![e_call("elephc_ftp_out_len", vec![])])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_alloc")])),
            s_if(
                e_var("_replied"),
                vec![
                    s_assign("response", e_var("_text")),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_binop(e_var("_status"), BinOp::BitAnd, e_int(1)), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds `ftp_nlist()`: returns the names in a directory (`NLST`).
pub(super) fn decl_fn_ftp_nlist() -> Stmt {
    function("ftp_nlist")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_nlist")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("directory"), e_str("ftp_nlist"), e_int(2), e_str("directory")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_nlist")])),
            s_assign("_count", e_call("elephc_ftp_list", vec![e_var("_handle"), e_int(0), e_var("directory"), e_call("strlen", vec![e_var("directory")])])),
            s_assign("_lines", e_call("__elephc_ftp_lines", vec![e_var("_count")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_nlist")])),
            s_if(
                e_binop(e_var("_count"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_lines")),
        ])
        .build()
}

/// Builds `ftp_rawlist()`: returns the raw listing of a directory (`LIST`, or `LIST -R`).
pub(super) fn decl_fn_ftp_rawlist() -> Stmt {
    function("ftp_rawlist")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .param_default("recursive", TypeExpr::Bool, e_bool(false))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_rawlist")])),
            s_assign("_count", e_call("elephc_ftp_list", vec![e_var("_handle"), e_ternary(e_var("recursive"), e_int(2), e_int(1)), e_var("directory"), e_call("strlen", vec![e_var("directory")])])),
            s_assign("_lines", e_call("__elephc_ftp_lines", vec![e_var("_count")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_rawlist")])),
            s_if(
                e_binop(e_var("_count"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_lines")),
        ])
        .build()
}

/// Builds `ftp_mlsd()`: returns the parsed machine listing of a directory (`MLSD`).
pub(super) fn decl_fn_ftp_mlsd() -> Stmt {
    function("ftp_mlsd")
        .param("ftp", t_mixed())
        .param("directory", TypeExpr::Str)
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_mlsd")])),
            s_assign("_count", e_call("elephc_ftp_list", vec![e_var("_handle"), e_int(3), e_var("directory"), e_call("strlen", vec![e_var("directory")])])),
            s_assign("_lines", e_call("__elephc_ftp_lines", vec![e_var("_count")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_mlsd")])),
            s_if(
                e_binop(e_var("_count"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_entries", e_array(vec![])),
            s_foreach(e_var("_lines"), None, "_line", vec![
                s_assign("_entry", e_call("__elephc_ftp_mlsd_line", vec![e_var("_line")])),
                s_if(
                    e_call("is_array", vec![e_var("_entry")]),
                    vec![
                        s_array_push("_entries", e_var("_entry")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("_entries")),
        ])
        .build()
}

/// Builds `ftp_systype()`: returns the system type (`SYST`).
pub(super) fn decl_fn_ftp_systype() -> Stmt {
    function("ftp_systype")
        .param("ftp", t_mixed())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_systype")])),
            s_return(e_call("__elephc_ftp_string_result", vec![e_var("_handle"), e_str("ftp_systype"), e_call("elephc_ftp_systype", vec![e_var("_handle")])])),
        ])
        .build()
}

/// Builds `ftp_pasv()`: switches passive mode on or off.
pub(super) fn decl_fn_ftp_pasv() -> Stmt {
    function("ftp_pasv")
        .param("ftp", t_mixed())
        .param("enable", TypeExpr::Bool)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_pasv")])),
            s_assign("_status", e_call("elephc_ftp_pasv", vec![e_var("_handle"), e_ternary(e_var("enable"), e_int(1), e_int(0))])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_pasv")])),
            s_return(e_binop(e_var("_status"), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds `ftp_size()`: returns the size of a file (`SIZE`), or -1.
pub(super) fn decl_fn_ftp_size() -> Stmt {
    function("ftp_size")
        .param("ftp", t_mixed())
        .param("filename", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_size")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("filename"), e_str("ftp_size"), e_int(2), e_str("filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_size")])),
            s_assign("_size", e_call("elephc_ftp_size", vec![e_var("_handle"), e_var("filename"), e_call("strlen", vec![e_var("filename")])])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_size")])),
            s_return(e_var("_size")),
        ])
        .build()
}

/// Builds `ftp_mdtm()`: returns the modification time of a file (`MDTM`), or -1.
pub(super) fn decl_fn_ftp_mdtm() -> Stmt {
    function("ftp_mdtm")
        .param("ftp", t_mixed())
        .param("filename", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_mdtm")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("filename"), e_str("ftp_mdtm"), e_int(2), e_str("filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_mdtm")])),
            s_assign("_time", e_call("elephc_ftp_mdtm", vec![e_var("_handle"), e_var("filename"), e_call("strlen", vec![e_var("filename")])])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_str("ftp_mdtm")])),
            s_return(e_var("_time")),
        ])
        .build()
}

/// Builds `ftp_rename()`: renames a file (`RNFR` and `RNTO`).
pub(super) fn decl_fn_ftp_rename() -> Stmt {
    function("ftp_rename")
        .param("ftp", t_mixed())
        .param("from", TypeExpr::Str)
        .param("to", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_rename")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_rename"), e_call("elephc_ftp_rename", vec![e_var("_handle"), e_var("from"), e_call("strlen", vec![e_var("from")]), e_var("to"), e_call("strlen", vec![e_var("to")])])])),
        ])
        .build()
}

/// Builds `ftp_delete()`: deletes a file (`DELE`).
pub(super) fn decl_fn_ftp_delete() -> Stmt {
    function("ftp_delete")
        .param("ftp", t_mixed())
        .param("filename", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_delete")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_delete"), e_call("elephc_ftp_delete", vec![e_var("_handle"), e_var("filename"), e_call("strlen", vec![e_var("filename")])])])),
        ])
        .build()
}

/// Builds `ftp_site()`: sends a `SITE` command.
pub(super) fn decl_fn_ftp_site() -> Stmt {
    function("ftp_site")
        .param("ftp", t_mixed())
        .param("command", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_site")])),
            s_return(e_call("__elephc_ftp_result", vec![e_var("_handle"), e_str("ftp_site"), e_call("elephc_ftp_site", vec![e_var("_handle"), e_var("command"), e_call("strlen", vec![e_var("command")])])])),
        ])
        .build()
}

/// Builds `ftp_close()`: closes the connection.
pub(super) fn decl_fn_ftp_close() -> Stmt {
    function("ftp_close")
        .param("ftp", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("__elephc_ftp_shutdown", vec![e_var("ftp"), e_str("ftp_close")])),
        ])
        .build()
}

/// Builds `ftp_quit()`: closes the connection; an alias of `ftp_close()`.
pub(super) fn decl_fn_ftp_quit() -> Stmt {
    function("ftp_quit")
        .param("ftp", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("__elephc_ftp_shutdown", vec![e_var("ftp"), e_str("ftp_quit")])),
        ])
        .build()
}

/// Builds `ftp_set_option()`: sets `FTP_TIMEOUT_SEC`, `FTP_AUTOSEEK` or `FTP_USEPASVADDRESS`.
pub(super) fn decl_fn_ftp_set_option() -> Stmt {
    function("ftp_set_option")
        .param("ftp", t_mixed())
        .param("option", TypeExpr::Int)
        .param_untyped("value")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_set_option")])),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_TIMEOUT_SEC")),
                vec![
                    s_if(
                        e_not(e_call("is_int", vec![e_var("value")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ftp_set_option(): Argument #3 ($value) must be of type int for the FTP_TIMEOUT_SEC option, "), BinOp::Concat, e_call("__elephc_ftp_type_name", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("value"), BinOp::LtEq, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("ftp_set_option(): Argument #3 ($value) must be greater than 0 for the FTP_TIMEOUT_SEC option")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(
                            e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)),
                            BinOp::And,
                            e_binop(e_var("value"), BinOp::GtEq, e_int(18446744073709)),
                        ),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("ftp_set_option(): Argument #3 ($value) must be less than 18446744073709 for the FTP_TIMEOUT_SEC option")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_ftp_set_option", vec![e_var("_handle"), e_int(2), e_var("value")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_AUTOSEEK")),
                vec![
                    s_if(
                        e_not(e_call("is_bool", vec![e_var("value")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_AUTOSEEK option, "), BinOp::Concat, e_call("__elephc_ftp_type_name", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_ftp_set_option", vec![e_var("_handle"), e_int(3), e_ternary(e_var("value"), e_int(1), e_int(0))])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_USEPASVADDRESS")),
                vec![
                    s_if(
                        e_not(e_call("is_bool", vec![e_var("value")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_USEPASVADDRESS option, "), BinOp::Concat, e_call("__elephc_ftp_type_name", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_ftp_set_option", vec![e_var("_handle"), e_int(4), e_ternary(e_var("value"), e_int(1), e_int(0))])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("ValueError", vec![e_str("ftp_set_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS")])),
        ])
        .build()
}

/// Builds `ftp_get_option()`: reads `FTP_TIMEOUT_SEC`, `FTP_AUTOSEEK` or `FTP_USEPASVADDRESS`.
pub(super) fn decl_fn_ftp_get_option() -> Stmt {
    function("ftp_get_option")
        .param("ftp", t_mixed())
        .param("option", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_get_option")])),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_TIMEOUT_SEC")),
                vec![
                    s_return(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(2)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_AUTOSEEK")),
                vec![
                    s_return(e_binop(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(3)]), BinOp::StrictEq, e_int(1))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_const("FTP_USEPASVADDRESS")),
                vec![
                    s_return(e_binop(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(4)]), BinOp::StrictEq, e_int(1))),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("ValueError", vec![e_str("ftp_get_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS")])),
        ])
        .build()
}

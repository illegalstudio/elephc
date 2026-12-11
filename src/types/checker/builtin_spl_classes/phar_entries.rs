//! Purpose:
//! Synthetic bodies of the `Phar`/`PharData` methods that name one entry: the ArrayAccess
//! methods, `addFromString()` and `delete()`. They take the name as php 8.5.10 does, as
//! written, never folded as a `phar://` URL is, with php's refusals and exceptions. Also the
//! directory refusals `PharFileInfo` asks before reading content or writing metadata.
//!
//! Called from:
//! - `super::phar::phar_methods()`.
//!
//! Key details:
//! - `offsetExists()` asks `__elephc_phar_has_entry`; the others send one packed request to
//!   `__elephc_phar_entry_op`: an op byte, the archive path, a NUL, the name and, for a write,
//!   a NUL and the contents.
//! - A name holding a NUL byte throws php's `ValueError` first, which also keeps the request's
//!   NUL separators unambiguous (the constructor refuses one in the path).
//! - The bridge answers `.` and a payload, `!B` or `!R` and php's message for a
//!   `BadMethodCallException` or `RuntimeException`, or nothing for a write php would fail with
//!   its `PharException`, which elephc does not model.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt};

use super::common::*;
use super::phar::{phar_forget_entry_body, phar_track_entry_body};

/// The local the methods keep the entry name in, named as php's parameter is.
const LOCAL_NAME: &str = "localName";
/// The local holding the bridge's answer.
const ANSWER: &str = "answer";

/// `$localName = (string) $offset;` followed by php's NUL-byte refusal for `method`.
fn offset_name_stmts(class: &str, method: &str) -> Vec<Stmt> {
    vec![
        assign_stmt(LOCAL_NAME, cast_expr(CastType::String, var_expr("offset"))),
        nul_refusal_stmt(class, method),
    ]
}

/// php's `ValueError` for a NUL byte in the `$localName` argument of `class::method()`.
fn nul_refusal_stmt(class: &str, method: &str) -> Stmt {
    reject_nul_byte_stmt(&format!("{class}::{method}"), 1, LOCAL_NAME)
}

/// The first `len` bytes of the bridge's answer.
fn answer_prefix(len: i64) -> Expr {
    function_call("substr", vec![var_expr(ANSWER), int_expr(0), int_expr(len)])
}

/// The bridge's answer from byte `from` on.
fn answer_from(from: i64) -> Expr {
    function_call("substr", vec![var_expr(ANSWER), int_expr(from)])
}

/// Whether the bridge's answer reports success.
fn answer_ok() -> Expr {
    binary_expr(answer_prefix(1), BinOp::StrictEq, string_expr("."))
}

/// Sends request `op` for `$localName` (with `contents` for a write) to `__elephc_phar_entry_op`
/// and throws the exception php throws when the answer carries one.
fn entry_op_stmts(op: &str, contents: Option<Expr>) -> Vec<Stmt> {
    let mut request = binary_expr(string_expr(op), BinOp::Concat, property_access(this_expr(), "path"));
    request = binary_expr(request, BinOp::Concat, string_expr("\0"));
    request = binary_expr(request, BinOp::Concat, var_expr(LOCAL_NAME));
    if let Some(contents) = contents {
        request = binary_expr(request, BinOp::Concat, string_expr("\0"));
        request = binary_expr(request, BinOp::Concat, contents);
    }
    send_entry_op_stmts(request)
}

/// Sends `request` to `__elephc_phar_entry_op` and throws the exception php throws when the
/// answer carries one.
fn send_entry_op_stmts(request: Expr) -> Vec<Stmt> {
    let mut body = vec![assign_stmt(ANSWER, function_call("__elephc_phar_entry_op", vec![request]))];
    for (tag, exception) in [("!B", "BadMethodCallException"), ("!R", "RuntimeException")] {
        body.push(if_stmt(
            binary_expr(answer_prefix(2), BinOp::StrictEq, string_expr(tag)),
            vec![throw_stmt(new_object_expr(exception, vec![answer_from(2)]))],
            None,
        ));
    }
    body
}

/// `PharFileInfo::getContent()`'s refusal of a directory, before the entry is read.
pub(super) fn file_info_content_check_stmts() -> Vec<Stmt> {
    send_entry_op_stmts(binary_expr(string_expr("c"), BinOp::Concat, property_access(this_expr(), "path")))
}

/// The refusal of a temporary directory by `PharFileInfo::setMetadata()` (`verb` `set`) and
/// `delMetadata()` (`delete`), before the metadata is written.
pub(super) fn file_info_metadata_write_check_stmts(verb: &str) -> Vec<Stmt> {
    let request = binary_expr(string_expr("m"), BinOp::Concat, property_access(this_expr(), "path"));
    send_entry_op_stmts(binary_expr(request, BinOp::Concat, string_expr(&format!("\0{verb}"))))
}

/// `offsetExists()`: the bridge lookup php's method makes, the name as written in the manifest
/// (outside the magic `.phar` names) or among the virtual directories.
pub(super) fn offset_exists_body(class: &str) -> Vec<Stmt> {
    let mut body = offset_name_stmts(class, "offsetExists");
    body.push(return_stmt(function_call(
        "__elephc_phar_has_entry",
        vec![property_access(this_expr(), "path"), var_expr(LOCAL_NAME)],
    )));
    body
}

/// `offsetGet()`: php's checks on the name as written, then a `PharFileInfo` for the URL php
/// builds (the archive's absolute path and the name).
pub(super) fn offset_get_body(class: &str) -> Vec<Stmt> {
    let mut body = offset_name_stmts(class, "offsetGet");
    body.extend(entry_op_stmts("g", None));
    body.push(return_stmt(new_object_expr("PharFileInfo", vec![answer_from(1)])));
    body
}

/// `offsetSet()`: the stub, alias and magic `.phar` refusals, then the write `addFromString()`
/// makes; a stream value is written with its remaining contents.
pub(super) fn offset_set_body(class: &str) -> Vec<Stmt> {
    let mut body = offset_name_stmts(class, "offsetSet");
    body.push(if_stmt(
        function_call("is_resource", vec![var_expr("value")]),
        vec![assign_stmt("contents", function_call("stream_get_contents", vec![var_expr("value")]))],
        Some(vec![assign_stmt("contents", cast_expr(CastType::String, var_expr("value")))]),
    ));
    body.extend(entry_op_stmts("s", Some(var_expr("contents"))));
    body.push(track_stored_name_stmt());
    body
}

/// `addFromString()`: php's `phar_add_file()` on the name as written.
pub(super) fn add_from_string_body(class: &str) -> Vec<Stmt> {
    let mut body = vec![nul_refusal_stmt(class, "addFromString")];
    body.extend(entry_op_stmts("a", Some(var_expr("contents"))));
    body.push(track_stored_name_stmt());
    body
}

/// Adds the name a successful write stored to the object's iteration list.
fn track_stored_name_stmt() -> Stmt {
    if_stmt(answer_ok(), phar_track_entry_body(answer_from(1)), None)
}

/// `offsetUnset()`: removes the entry keyed exactly by the name, if any.
pub(super) fn offset_unset_body(class: &str) -> Vec<Stmt> {
    let mut body = offset_name_stmts(class, "offsetUnset");
    body.extend(entry_op_stmts("u", None));
    body.push(if_stmt(answer_ok(), phar_forget_entry_body(var_expr(LOCAL_NAME)), None));
    body
}

/// `delete()`: removes the entry keyed exactly by the name, or throws php's
/// `BadMethodCallException` when there is none.
pub(super) fn delete_body(class: &str) -> Vec<Stmt> {
    let mut body = vec![nul_refusal_stmt(class, "delete")];
    body.extend(entry_op_stmts("d", None));
    body.push(if_stmt(answer_ok(), phar_forget_entry_body(var_expr(LOCAL_NAME)), None));
    body.push(return_stmt(answer_ok()));
    body
}

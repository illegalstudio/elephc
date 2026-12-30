//! Purpose:
//! Declares the native asynchronous, COPY and large-object operations.
//!
//! Called from:
//! - The pgsql module injector.
//!
//! Key details:
//! - PHP adapters enter the ordinary EIR pipeline as internal declarations.

use super::build::{external, owner};
use elephc_chopper::syntax::parser::ast::{CType::*, Program};
use crate::synthetic_class::s_namespace;

/// Registers native signatures and the PHP declarations that consume them.
pub fn declarations() -> Program {
    let mut out = vec![
        external(
            "send",
            &[
                ("key", Int),
                ("operation", Int),
                ("name", Str),
                ("sql", Str),
                ("frame", Str),
            ],
            Int,
        ),
        external("next_result", &[("key", Int)], Int),
        external(
            "async_state",
            &[("key", Int), ("operation", Int), ("value", Int)],
            Int,
        ),
        external(
            "poll",
            &[("fd", Int), ("read", Int), ("write", Int), ("until", Int)],
            Int,
        ),
        external(
            "descriptor",
            &[("resource", Ptr), ("socket_only", Int)],
            Int,
        ),
        external("notify", &[("key", Int)], Int),
        external("notify_text", &[("payload", Int)], Str),
        external(
            "trace",
            &[("key", Int), ("fd", Int), ("flags", Int), ("mode", Str)],
            Int,
        ),
        external("copy_marker", &[("marker", Str)], NullableStr),
        external(
            "copy_start",
            &[("key", Int), ("query", Str), ("incoming", Int)],
            Int,
        ),
        external(
            "copy_write",
            &[("key", Int), ("data", Str), ("legacy", Int)],
            Int,
        ),
        external(
            "copy_end",
            &[("key", Int), ("error", NullableStr), ("mode", Int)],
            Int,
        ),
        external("copy_read", &[("key", Int)], NullableStr),
        external("lob_parse_oid", &[("oid", Str)], Int),
        external(
            "lob_oid",
            &[("key", Int), ("oid", Int), ("unlink", Int)],
            Int,
        ),
        external(
            "lob_open",
            &[("key", Int), ("oid", Int), ("mode", Int), ("create", Int)],
            Int,
        ),
        external("lob_release", &[("key", Int)], Int),
        external(
            "lob_position",
            &[("key", Int), ("op", Int), ("offset", Int), ("whence", Int)],
            Int,
        ),
        external("lob_read", &[("key", Int), ("length", Int)], NullableStr),
        external("lob_write", &[("key", Int), ("data", Str)], Int),
        s_namespace("PgSql", vec![owner("Lob", "lob_release", false)]),
    ];
    for source in [
        include_str!("advanced_async.php"),
        include_str!("advanced_copy.php"),
        include_str!("advanced_lob.php"),
    ] {
        out.extend(super::build::parse_adapter(source));
    }
    out
}

/// A COPY result may carry arrays or false. The wrapper validates its actual value
/// against the selected PHP profile before it starts the COPY operation.
pub fn allow_dynamic_copy_rows(program: &mut Program, version: elephc_core::php_version::PhpVersion) {
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use crate::synthetic_class::*;

    let Some((params, body)) = program.iter_mut().find_map(|stmt| match &mut stmt.kind {
        StmtKind::FunctionDecl { name, params, body, .. } if name == "pg_copy_from" => Some((params, body)),
        _ => None,
    }) else { return };
    let (predicate, expected) = if version >= elephc_core::php_version::PhpVersion::Php85 {
        ("is_iterable", "Traversable|array")
    } else {
        ("is_array", "array")
    };
    params[2].1 = Some(t_mixed());
    body.insert(0, super::build::when(
        e_not(e_call(predicate, vec![e_var("rows")])),
        vec![s_throw(e_new_fq("TypeError", vec![e_concat_all(vec![
            e_str(&format!("pg_copy_from(): Argument #3 ($rows) must be of type {expected}, ")),
            super::relational::value_type("rows"),
            e_str(" given"),
        ])]))],
    ));
}

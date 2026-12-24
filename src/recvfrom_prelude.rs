//! Purpose:
//! Injects PHP's `stream_socket_recvfrom` as an elephc-PHP declaration over an internal receive builtin.
//!
//! Called from:
//! - `crate::pipeline::compile()`, the codegen test harness, and the error-test harness.
//!
//! Key details:
//! - `stream_socket_recvfrom` is a `PreludeProvided` contract: the declaration below is the
//!   implementation, so `$address` is an ordinary by-reference parameter and any writable
//!   variable (an undefined local, a by-reference parameter forwarded by a wrapper, a
//!   property, an array element) receives the sender address.
//! - `$address` is set to null first, then to the sender address string (empty for a
//!   connected stream or a unix pair, as in php) once the receive succeeds, like php's
//!   `ZEND_TRY_ASSIGN_REF_NULL` / `ZEND_TRY_ASSIGN_REF_STR`.
//! - The receive itself is `__elephc_stream_socket_recvfrom`, which writes the address to a
//!   plain string local owned by this declaration.

use crate::parser::ast::{BinOp, Program, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_int, e_null, e_str, e_var, function, s_assign, s_if, s_return,
    t_union,
};

/// Returns the public `stream_socket_recvfrom` declaration.
pub(crate) fn recvfrom_declarations() -> Program {
    let reported = e_binop(e_var("received"), BinOp::StrictNotEq, e_bool(false));
    let body = vec![
        s_assign("address", e_null()),
        s_assign("sender", e_str("")),
        s_assign(
            "received",
            e_call(
                "__elephc_stream_socket_recvfrom",
                vec![e_var("socket"), e_var("length"), e_var("flags"), e_var("sender")],
            ),
        ),
        s_if(reported, vec![s_assign("address", e_var("sender"))], vec![], None),
        s_return(e_var("received")),
    ];
    vec![function("stream_socket_recvfrom")
        .param_untyped("socket")
        .param("length", TypeExpr::Int)
        .param_default("flags", TypeExpr::Int, e_int(0))
        .param_by_ref_default("address", None, e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(body)
        .build()]
}

/// Prepends `stream_socket_recvfrom` when the program references it directly or by literal name.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let usage = crate::prelude_prune::usage::collect(&program);
    if !usage.references("stream_socket_recvfrom")
        && !usage.literals.contains("stream_socket_recvfrom")
    {
        return program;
    }
    let mut declarations = recvfrom_declarations();
    inventory.record_program("stream_socket_recvfrom", &declarations);
    declarations.extend(program);
    declarations
}

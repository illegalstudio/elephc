//! Binds PHP `sys_getloadavg` to the typed system-load runtime operation.

builtin! {
    contract: "sys_getloadavg",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::SysGetloadavg,
    ),
}

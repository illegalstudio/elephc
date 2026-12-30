//! Installs the root crate's hook slots once per test process: in-process
//! compile helpers reach extracted crates that read them.

#[ctor::ctor]
fn install_root_hooks() {
    elephc::prelude_hooks::install_prelude_hooks();
    // Install the runtime-fn arity hook that `elephc-ir` consults during
    // validation, without building the full builtin registry.
    elephc::builtins::registry::install_runtime_fn_arity_hook();
}

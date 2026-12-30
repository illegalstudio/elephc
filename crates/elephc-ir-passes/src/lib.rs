pub mod ir_passes;
pub mod stack_numeric;

#[cfg(test)]
#[ctor::ctor]
fn install_test_hooks() {
    elephc_ir::set_runtime_fn_arity_hook(|_| Some((0, None)));
}

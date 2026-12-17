//! Purpose:
//! Normalizes descriptor-invoker callable arguments through the existing callable selectors.
//!
//! Called from:
//! - `crate::codegen::finalize_user_asm()` after all descriptor invokers are known.
//!
//! Key details:
//! - Accepts a borrowed Mixed cell in the integer result register and returns an owned descriptor.
//! - The source has a stable frame home, while its invoker owns exception cleanup.
//! - Invalid callable shapes raise TypeError instead of reaching a native descriptor dereference.

use crate::codegen::shared_helper::{helper_function, helper_value};
use crate::codegen::shared_state::SharedCodegenState;
use crate::codegen::{abi, context::FunctionContext, data_section::DataSection, emit::Emitter, frame};
use crate::ir::Module;
use crate::types::PhpType;

use super::Result;

/// Shared entry using the same result-register convention as runtime value coercions.
pub(in crate::codegen) const CALLABLE_ARGUMENT_NORMALIZER: &str = "_eir_callable_argument_normalizer";

/// Emits one normalizer with a stored source and a preserved nested-call register on every target.
pub(in crate::codegen) fn emit_callable_argument_normalizer(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
) -> Result<()> {
    let mut function = helper_function(CALLABLE_ARGUMENT_NORMALIZER, PhpType::Callable);
    let callback_context = crate::codegen::eval_callable_helpers::module_needs_eval_callable_descriptor_support(module)
        .then(|| function.add_local(None, crate::ir::IrType::I64, PhpType::Int, crate::ir::LocalKind::EvalContext));
    let layout = frame::layout_for_function(&function, emitter.target, false, false, false);
    let saved_nested_offset = layout.frame_size - 8;
    let frame_size = layout.frame_size + 16;
    let mut ctx = FunctionContext::new(
        module, &function, emitter, data, shared, layout, false, false, false, None,
    );
    // This body IS the shared resolver: it owns an eval context slot a selector cannot reach.
    ctx.inline_callable_selectors = true;
    ctx.emitter.blank();
    ctx.emitter.comment("shared callable argument normalization");
    ctx.emitter.label_global(CALLABLE_ARGUMENT_NORMALIZER);
    abi::emit_frame_prologue(ctx.emitter, frame_size);
    let nested = abi::nested_call_reg(ctx.emitter);
    abi::store_at_offset(ctx.emitter, nested, saved_nested_offset);
    ctx.store_result_value(helper_value())?;
    if let Some(slot) = callback_context {
        // Objects identify their own owner. Named callbacks use the scoped native caller
        // when this helper has no source eval frame of its own.
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
        ctx.load_value_to_reg(helper_value(), abi::int_arg_reg_name(ctx.emitter.target, 1))?;
        let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_object_context");
        abi::emit_call_label(ctx.emitter, &symbol);
        let offset = ctx.local_offset(slot)?;
        abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
    }
    super::callables::emit_runtime_normalizer_descriptor_value(
        &mut ctx, helper_value(), "callable argument",
        "Argument must be a valid callback",
    )?;
    abi::load_at_offset(ctx.emitter, nested, saved_nested_offset);
    abi::emit_frame_restore(ctx.emitter, frame_size);
    abi::emit_return(ctx.emitter);
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::Target;

    /// Multiple unrestricted boxed invocation sites reuse one complete candidate resolver in a
    /// program that links the eval bridge (the scope-aware open dispatcher serves the others).
    #[test]
    fn boxed_descriptor_invocations_share_candidate_tables_on_every_target() {
        let source = "<?php function sharedBoxedFirst(mixed $callback, array $args): mixed { \
            return call_user_func_array($callback, $args); } \
            function sharedBoxedSecond(mixed $callback, array $args): mixed { \
            return call_user_func_array($callback, $args); } \
            function sharedBoxedTarget(string $value): string { return $value; } \
            $code = $argc > 0 ? 'return 1;' : ''; eval($code);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."),
                Target::parse(name).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            for function in ["sharedBoxedFirst", "sharedBoxedSecond"] {
                let body = assembly.split_once(&format!("@fn name={function} symbol=")).unwrap().1
                    .split_once(&format!("@endfn name={function}")).unwrap().0;
                assert_eq!(body.matches(super::CALLABLE_ARGUMENT_NORMALIZER).count(), 1,
                    "{name}: {function} resolves its callback through the shared entry");
                assert!(!body.contains("runtime_string_descriptor_next")
                    && !body.contains("callable_array_instance_next"),
                    "{name}: {function} must not copy the candidate tables");
                assert!(body.contains("__rt_callable_invoke_owned_descriptor_args"),
                    "{name}: {function} transfers its selected descriptor to bounded invocation");
            }
            assert_eq!(assembly.matches(&format!("{}:\n", super::CALLABLE_ARGUMENT_NORMALIZER)).count(), 1,
                "{name}: emit one resolver for the module");
        }
    }

    /// Shared argument normalization discovers an eval closure owner without a source eval local.
    fn verify_callable_argument_normalizer_discovers_eval_callback_owner(name: &str) {
        let source = "<?php function acceptOwnedEvalCallback(callable $callback): mixed { return $callback(); } \
            class NativeNormalizerInvoke { public function __invoke(): int { return 2; } } \
            function makeNativeNormalizerInvoke(): mixed { return new NativeNormalizerInvoke(); } \
            $callback = makeNativeNormalizerInvoke(); \
            if (!is_callable($callback)) { throw new TypeError('expected an invokable object'); } \
            acceptOwnedEvalCallback($callback); \
            $code = $argc > 0 ? 'acceptOwnedEvalCallback(function (): int { return 1; });' : ''; eval($code);";
            let target = Target::parse(name).unwrap();
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let helper = assembly.split_once("_eir_callable_argument_normalizer:\n").unwrap().1;
            let owner = helper.find("__elephc_eval_object_context").unwrap();
            let probe = helper.find("__elephc_eval_is_callable").unwrap();
            let wrapper = helper.find("__elephc_eval_wrap_callback").unwrap();
            assert!(owner < probe && probe < wrapper,
                "{name}: native shape misses must discover and probe the callback's real owner");
            let string_miss = helper.lines().skip_while(|line|
                !(line.contains("_mixed_string_descriptor_missing_") && line.ends_with(':')))
                .skip(1).take_while(|line| !line.ends_with(':')).collect::<Vec<_>>().join("\n");
            // The miss reaches the eval probe through the closure fallback's fatal label or, when
            // the bridge can also declare plain functions, through the by-name eval adapter label.
            assert!(string_miss.contains("mixed_callable_value_not_callable")
                || string_miss.contains("mixed_callable_value_string_eval"),
                "{name}: an unknown native name must reach the eval callback probe: {string_miss}");
    }

    /// A closed-world module that links the bridge for another reason (a dependency's
    /// `spl_autoload_register`) must not route callable normalization through the eval scope ABI:
    /// that hybrid state made the Symfony demo spin in `__elephc_eval_object_is_a`.
    #[test]
    fn a_no_interpreter_module_keeps_the_normalizer_off_the_eval_abi() {
        let source = "<?php \
            function sharedNoInterpreterFirst(mixed $callback, array $args): mixed { \
                return call_user_func_array($callback, $args); } \
            function sharedNoInterpreterSecond(mixed $callback, array $args): mixed { \
                return call_user_func_array($callback, $args); }";
        let target = Target::parse("macos-aarch64").unwrap();
        let mut module = crate::ir_lower::tests::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            target,
        );
        module.no_interpreter = true;
        module.required_runtime_features.eval_bridge = true;
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let body = assembly
            .split_once(&format!("{}:\n", super::CALLABLE_ARGUMENT_NORMALIZER))
            .expect("the shared normalizer is emitted")
            .1;
        // The next helper starts on an unindented label; instructions are indented.
        let body = body
            .split_inclusive('\n')
            .take_while(|line| line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty())
            .collect::<String>();
        assert!(
            body.contains("ret") || body.contains("bl "),
            "the normalizer body was found: {body}"
        );
        assert!(
            !body.contains("__elephc_eval_"),
            "the closed-world normalizer must not call the eval scope ABI: {body}"
        );
    }

    /// Verifies eval owner discovery on macOS ARM64.
    #[test]
    fn callable_argument_normalizer_eval_owner_macos_aarch64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("macos-aarch64");
    }

    /// Verifies eval owner discovery on iOS devices.
    #[test]
    fn callable_argument_normalizer_eval_owner_ios_arm64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("ios-arm64");
    }

    /// Verifies eval owner discovery on the iOS simulator.
    #[test]
    fn callable_argument_normalizer_eval_owner_ios_sim_arm64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("ios-sim-arm64");
    }

    /// Verifies eval owner discovery on Linux ARM64.
    #[test]
    fn callable_argument_normalizer_eval_owner_linux_aarch64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("linux-aarch64");
    }

    /// Verifies eval owner discovery on Linux x86_64.
    #[test]
    fn callable_argument_normalizer_eval_owner_linux_x86_64() {
        verify_callable_argument_normalizer_discovers_eval_callback_owner("linux-x86_64");
    }
}

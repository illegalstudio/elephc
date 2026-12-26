//! Purpose:
//! Selects the descriptor of a bound method callable (`$x->m(...)`) from the receiver's runtime
//! class, at the point where the callable is created.
//!
//! Called from:
//! - `crate::codegen::lower_inst::callable_descriptors` for instance first-class callables.
//! - Static callable recovery, which must not bind a body the runtime class can replace.
//!
//! Key details:
//! - `crate::types::receiver_methods` owns the PHP selection rules, private scope methods included.
//! - Each case installs the selected method's own entry and invoker, so an override's defaults,
//!   extra parameters, and return storage are honored whatever the static type declares.
//! - An unmatched class keeps the static type's body when it has one, and throws otherwise.

use crate::codegen::platform::Arch;
use crate::codegen::{abi, callable_descriptor};
use crate::intrinsics::{IntrinsicCall, IntrinsicCallKind};
use crate::ir::ValueId;
use crate::names::php_symbol_key;
use crate::types::receiver_methods::{
    method_for_runtime_class, runtime_class_selects_method, runtime_classes_of,
};
use crate::types::{FunctionSig, PhpType};

use super::super::super::context::FunctionContext;
use super::super::method_dispatch::{guard_static_method_receiver, phar_archive_helper_class};
use super::super::{class_method_body_exists, exceptions};
use super::runtime_instance_method_descriptor_template;
use crate::codegen::{CodegenIrError, Result};

/// One method body and the runtime classes, beyond the static type's own choice, that run it.
struct RuntimeClassCase {
    class_ids: Vec<u64>,
    impl_class: String,
    sig: FunctionSig,
}

/// Returns whether the receiver's runtime class can replace the body `static_class` names.
pub(in crate::codegen::lower_inst) fn receiver_method_is_open(
    ctx: &FunctionContext<'_>,
    static_class: &str,
    method_key: &str,
) -> bool {
    runtime_class_selects_method(
        &ctx.module.class_infos,
        &ctx.module.interface_infos,
        static_class,
        method_key,
        ctx.lexical_class(),
    )
}

/// Returns whether an instance method has code a descriptor entry can call.
fn method_has_descriptor_entry(ctx: &FunctionContext<'_>, class: &str, method_key: &str) -> bool {
    // Only resume has the ordinary descriptor ABI among the bodyless Fiber instance methods.
    // Start needs its dedicated argument array; state predicates need a hidden state operand.
    class_method_body_exists(ctx, class, method_key)
        || IntrinsicCall::instance_method(class, method_key)
            .is_some_and(|intrinsic| intrinsic.kind() == IntrinsicCallKind::FiberResume)
}

/// Groups the runtime classes that run a body other than `default_impl` by that body.
fn runtime_class_cases(
    ctx: &FunctionContext<'_>,
    static_class: &str,
    method_key: &str,
    default_impl: Option<&str>,
) -> Vec<RuntimeClassCase> {
    let (classes, interfaces) = (&ctx.module.class_infos, &ctx.module.interface_infos);
    let mut cases: Vec<RuntimeClassCase> = Vec::new();
    for (class_name, info) in runtime_classes_of(classes, interfaces, static_class) {
        // A program that never uses Phar does not link the bridge its method bodies call.
        if !ctx.module.required_runtime_features.phar_archive
            && phar_archive_helper_class(ctx, class_name)
        {
            continue;
        }
        let Some(selected) =
            method_for_runtime_class(classes, interfaces, class_name, method_key, ctx.lexical_class())
        else {
            continue;
        };
        if default_impl == Some(selected.impl_class) {
            continue;
        }
        if let Some(case) = cases
            .iter_mut()
            .find(|case| case.impl_class == selected.impl_class && case.sig == *selected.signature)
        {
            case.class_ids.push(info.class_id);
        } else {
            cases.push(RuntimeClassCase {
                class_ids: vec![info.class_id],
                impl_class: selected.impl_class.to_string(),
                sig: selected.signature.clone(),
            });
        }
    }
    cases
}

/// Materializes the receiver-bound descriptor of `$receiver->method(...)` in the result register.
pub(in crate::codegen::lower_inst) fn emit_receiver_method_descriptor(
    ctx: &mut FunctionContext<'_>,
    receiver: ValueId,
    static_class: &str,
    method_name: &str,
) -> Result<()> {
    let method_key = php_symbol_key(method_name);
    let default = method_for_runtime_class(
        &ctx.module.class_infos,
        &ctx.module.interface_infos,
        static_class,
        &method_key,
        ctx.lexical_class(),
    )
    .map(|selected| (selected.impl_class.to_string(), selected.signature.clone()))
    .filter(|(impl_class, _)| method_has_descriptor_entry(ctx, impl_class, &method_key));
    let default_impl = default.as_ref().map(|(impl_class, _)| impl_class.as_str());
    let cases = runtime_class_cases(ctx, static_class, &method_key, default_impl);
    let concrete = ctx.module.class_infos.get(static_class).is_some_and(|info| !info.is_abstract);
    if default.is_none() && concrete {
        return Err(CodegenIrError::unsupported(format!(
            "instance first-class callable '{}::{}' without emitted method body",
            static_class, method_name
        )));
    }

    let default_label = match &default {
        Some((impl_class, sig)) => Some(
            runtime_instance_method_descriptor_template(
                ctx, static_class, method_name, &method_key, impl_class, sig,
            )?
            .descriptor_label,
        ),
        None => None,
    };
    let receiver_ty = PhpType::Object(static_class.to_string());
    if let (Some(label), true) = (&default_label, cases.is_empty()) {
        return super::super::emit_runtime_descriptor_with_receiver_capture(
            ctx, label, receiver, &receiver_ty,
        );
    }

    // Templates are emitted before the ladder: each one places its shared wrapper code inline.
    let mut case_labels = Vec::with_capacity(cases.len());
    for case in &cases {
        case_labels.push(if method_has_descriptor_entry(ctx, &case.impl_class, &method_key) {
            Some(
                runtime_instance_method_descriptor_template(
                    ctx, &case.impl_class, method_name, &method_key, &case.impl_class, &case.sig,
                )?
                .descriptor_label,
            )
        } else {
            None
        });
    }

    guard_static_method_receiver(ctx, receiver, method_name)?;
    let source_reg = abi::int_result_reg(ctx.emitter);
    let selected = ctx.next_label("receiver_callable_selected");
    let missing = ctx.next_label("receiver_callable_missing");
    let branch_labels =
        cases.iter().map(|_| ctx.next_label("receiver_callable_case")).collect::<Vec<_>>();
    ctx.load_value_to_result(receiver)?;
    emit_class_id_ladder(ctx, source_reg, &cases, &branch_labels);
    match &default_label {
        Some(label) => {
            abi::emit_symbol_address(ctx.emitter, source_reg, label);
            abi::emit_jump(ctx.emitter, &selected);
        }
        None => abi::emit_jump(ctx.emitter, &missing),
    }
    for (branch, descriptor) in branch_labels.iter().zip(&case_labels) {
        ctx.emitter.label(branch);
        match descriptor {
            Some(label) => {
                abi::emit_symbol_address(ctx.emitter, source_reg, label);
                abi::emit_jump(ctx.emitter, &selected);
            }
            None => abi::emit_jump(ctx.emitter, &missing),
        }
    }
    ctx.emitter.label(&missing);
    exceptions::emit_error(
        ctx,
        &format!(
            "Cannot create a callable for {}::{}(): the receiver's class has no compiled method body",
            static_class, method_name
        ),
    );
    ctx.emitter.label(&selected);
    emit_descriptor_from_selected_header(ctx, receiver, &receiver_ty)
}

/// Branches to the matching case label by the class id of the object in `object_reg`, and falls
/// through when no case names it.
fn emit_class_id_ladder(
    ctx: &mut FunctionContext<'_>,
    object_reg: &str,
    cases: &[RuntimeClassCase],
    labels: &[String],
) {
    let class_reg = abi::symbol_scratch_reg(ctx.emitter);
    let expected_reg = abi::secondary_scratch_reg(ctx.emitter);
    // -- select the method body by the receiver's class id --
    abi::emit_load_from_address(ctx.emitter, class_reg, object_reg, 0);
    for (case, label) in cases.iter().zip(labels) {
        for class_id in &case.class_ids {
            abi::emit_load_int_immediate(ctx.emitter, expected_reg, *class_id as i64);
            ctx.emitter.instruction(&format!("cmp {}, {}", class_reg, expected_reg)); // compare the receiver's runtime class with this case
            match ctx.emitter.target.arch {
                Arch::AArch64 => ctx.emitter.instruction(&format!("b.eq {}", label)), // bind the method body this class runs
                Arch::X86_64 => ctx.emitter.instruction(&format!("je {}", label)), // bind the method body this class runs
            }
        }
    }
}

/// Allocates a runtime descriptor from the static header in the result register and captures the
/// receiver in slot zero.
fn emit_descriptor_from_selected_header(
    ctx: &mut FunctionContext<'_>,
    receiver: ValueId,
    receiver_ty: &PhpType,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let descriptor_reg = abi::nested_call_reg(ctx.emitter);
    let header_reg = abi::symbol_scratch_reg(ctx.emitter);
    let total_bytes = callable_descriptor::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET + 16;
    // -- retain the receiver and allocate its runtime descriptor --
    abi::emit_push_reg(ctx.emitter, result_reg);
    ctx.load_value_to_result(receiver)?;
    if !ctx.value_can_transfer_ownership_to_consumer(receiver)? {
        abi::emit_incref_if_refcounted(ctx.emitter, receiver_ty);
    }
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, total_bytes as i64);
    abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
    ctx.emitter.instruction(&format!("mov {}, {}", descriptor_reg, result_reg)); // keep the new descriptor while filling it
    // -- copy the selected header and capture the receiver --
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_pop_reg(ctx.emitter, header_reg);
    callable_descriptor::emit_copy_descriptor_header_to_runtime(
        ctx.emitter, descriptor_reg, header_reg,
    );
    callable_descriptor::emit_store_current_result_to_runtime_capture(
        ctx.emitter, descriptor_reg, 0, receiver_ty,
    );
    if descriptor_reg != result_reg {
        ctx.emitter.instruction(&format!("mov {}, {}", result_reg, descriptor_reg)); // return the receiver-bound callable descriptor
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::Target;

    /// Returns the assembly of `bind()` for a program, lowered and generated for `target`.
    fn bind_assembly(source: &str, target: &str) -> String {
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            Target::parse(target).expect("supported target"),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .expect("bound method callables generate on every target");
        let body = assembly.split_once("@fn name=bind symbol=").expect("bind is emitted").1;
        body.split("@fn name=").next().expect("a split yields a first part").to_string()
    }

    /// Every target compares the runtime class only when an override can replace the method.
    #[test]
    fn receiver_class_selects_the_descriptor_on_every_target() {
        let open = "<?php class A { public function m(int $x): int { return $x; } } \
            class B extends A { public function m(int $x): int { return $x + 1; } } \
            function bind(A $a): Closure { return $a->m(...); } echo bind(new B)(1);";
        let interface = "<?php interface I { public function m(int $x): int; } \
            class A implements I { public function m(int $x): int { return $x; } } \
            class B implements I { public function m(int $x): int { return $x + 1; } } \
            function bind(I $a): Closure { return $a->m(...); } echo bind(new B)(1);";
        let closed = "<?php class A { public function m(int $x): int { return $x; } } \
            class B extends A {} \
            function bind(A $a): Closure { return $a->m(...); } echo bind(new B)(1);";
        for target in ["linux-x86_64", "linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            assert!(bind_assembly(open, target).contains("receiver_callable_case"),
                "{target}: an overridden method dispatches");
            assert!(bind_assembly(interface, target).contains("receiver_callable_case"),
                "{target}: an interface method dispatches");
            assert!(!bind_assembly(closed, target).contains("receiver_callable_case"),
                "{target}: a method with one body binds it directly");
        }
    }
}

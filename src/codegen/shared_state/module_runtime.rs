//! Purpose:
//! Caches immutable source-module runtime flags used by function emission.
//!
//! Called from:
//! - Function context construction and block emission frame setup.
//!
//! Key details:
//! - One SharedCodegenState belongs to one immutable source-body graph.
//! - Wrapper snapshots only extend literals and preserve the same body facts.
//! - Generated runtime requirements remain separately tracked during emission.

use super::SharedCodegenState;
use crate::ir::{Immediate, Module, Op, PcntlRuntime};

/// Read-only module properties that must agree for every emitted function frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::codegen) struct ModuleRuntimeFacts {
    pub(in crate::codegen) pcntl_async_signals: bool,
    pub(in crate::codegen) pcntl_signal_handlers: bool,
    pub(in crate::codegen) backtrace: bool,
    pub(in crate::codegen) cleanup_cannot_call_php: bool,
}

/// Proves a closed native program has no PHP-capable owner-retirement route.
/// Open eval, native code, coroutines, callback resources and user destructors decline the proof.
fn cleanup_cannot_call_php(module: &Module) -> bool {
    let features = &module.required_runtime_features;
    if features.eval_bridge || features.descriptor_invoker || features.fiber || features.generator
        || features.ffi || features.web || features.user_stream_wrapper
        || features.popen_resource || features.directory_resource || module.web
        || !module.extern_decls.is_empty() || !module.extern_class_infos.is_empty()
        || module.uses_pcntl_runtime(PcntlRuntime::Signal)
        || module.uses_pcntl_runtime(PcntlRuntime::AsyncSignals)
    {
        return false;
    }
    if module.class_infos.values().any(|class| {
        class.methods.keys().chain(class.method_impl_classes.keys())
            .any(|name| name.eq_ignore_ascii_case("__destruct"))
    }) {
        return false;
    }
    module.functions.iter().chain(&module.class_methods).chain(&module.closures)
        .chain(&module.fiber_wrappers).chain(&module.callback_wrappers)
        .chain(&module.extern_callback_trampolines).chain(&module.runtime_callable_invokers)
        .all(|function| function.values.iter().all(|value| {
            !contains_resource(&value.php_type)
        }))
}

/// Keeps semantic resource ownership visible before representation lowering erases it to an int.
fn contains_resource(ty: &crate::types::PhpType) -> bool {
    use crate::types::PhpType;
    match ty {
        PhpType::Resource(_) => true,
        PhpType::Array(inner) | PhpType::Buffer(inner) => contains_resource(inner),
        PhpType::AssocArray { key, value } => contains_resource(key) || contains_resource(value),
        PhpType::Union(members) => members.iter().any(contains_resource),
        _ => false,
    }
}

impl SharedCodegenState {
    /// Discovers borrowed global addresses once, including every emitted function table.
    pub(in crate::codegen) fn global_has_reference(&self, module: &Module, name: &str) -> bool {
        self.global_reference_names.get_or_init(|| {
            module.functions.iter().chain(&module.class_methods).chain(&module.closures)
                .chain(&module.fiber_wrappers).chain(&module.callback_wrappers)
                .chain(&module.extern_callback_trampolines).chain(&module.runtime_callable_invokers)
                .flat_map(|function| &function.instructions)
                .filter(|inst| inst.op == Op::LoadGlobalRefCell)
                .filter_map(|inst| match inst.immediate {
                    Some(Immediate::GlobalName(id)) => module.data.global_names.get(id.as_raw() as usize).cloned(),
                    _ => None,
                }).collect()
        }).contains(name)
    }

    /// Computes source-body flags once, preserving the existing complete-module predicates.
    pub(in crate::codegen) fn module_runtime_facts(&self, module: &Module) -> ModuleRuntimeFacts {
        *self.module_runtime_facts.get_or_init(|| ModuleRuntimeFacts {
            pcntl_async_signals: module.uses_pcntl_runtime(PcntlRuntime::AsyncSignals),
            pcntl_signal_handlers: module.uses_pcntl_runtime(PcntlRuntime::Signal),
            backtrace: crate::codegen::frame::module_uses_backtrace(module),
            cleanup_cannot_call_php: cleanup_cannot_call_php(module),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;
    use crate::ir::{Builder, Function, Immediate, IrType, Op, Ownership, RuntimeCallTarget, Terminator};
    use crate::types::PhpType;

    /// Opaque execution capabilities always decline the closed-owner cleanup proof on all targets.
    #[test]
    fn closed_program_cleanup_declines_open_execution_and_resources() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let plain = Module::new(Target::parse(target).unwrap());
            assert!(cleanup_cannot_call_php(&plain), "{target}");
            for kind in 0..10 {
                let mut module = plain.clone();
                match kind {
                    0 => module.required_runtime_features.eval_bridge = true,
                    1 => module.required_runtime_features.descriptor_invoker = true,
                    2 => module.required_runtime_features.fiber = true,
                    3 => module.required_runtime_features.generator = true,
                    4 => module.required_runtime_features.ffi = true,
                    5 => module.required_runtime_features.web = true,
                    6 => module.required_runtime_features.user_stream_wrapper = true,
                    7 => module.required_runtime_features.popen_resource = true,
                    8 => module.required_runtime_features.directory_resource = true,
                    _ => module.functions.push(signal_body()),
                }
                assert!(!cleanup_cannot_call_php(&module), "{target}, capability {kind}");
            }
            for table in 0..7 {
                let mut module = plain.clone();
                let mut function = Function::new("resource".into(), IrType::Void, PhpType::Void);
                {
                    let mut builder = Builder::new(&mut function);
                    let entry = builder.create_named_block("entry", Vec::new());
                    builder.set_entry(entry);
                    builder.position_at_end(entry);
                    builder.emit_const_i64(0);
                    builder.terminate(Terminator::Return { value: None });
                }
                function.values[0].php_type = PhpType::Resource(Some("opaque".into()));
                match table {
                    0 => module.functions.push(function),
                    1 => module.class_methods.push(function),
                    2 => module.closures.push(function),
                    3 => module.fiber_wrappers.push(function),
                    4 => module.callback_wrappers.push(function),
                    5 => module.extern_callback_trampolines.push(function),
                    _ => module.runtime_callable_invokers.push(function),
                }
                assert!(!cleanup_cannot_call_php(&module), "{target}, resource table {table}");
            }
        }
    }

    /// Creates a metadata-only function with both typed signal operations.
    fn signal_body() -> Function {
        let mut function = Function::new("signal_feature".into(), IrType::Void, PhpType::Void);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        for target in [PcntlRuntime::AsyncSignals, PcntlRuntime::Signal] {
            builder.emit(Op::RuntimeCall, Vec::new(),
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(target))),
                IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        builder.terminate(Terminator::Return { value: None });
        function
    }

    /// Signal discovery includes all seven emitted function-like tables on every target.
    #[test]
    fn module_runtime_facts_include_every_function_table() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for table in 0..7 {
                let mut module = Module::new(Target::parse(target).unwrap());
                let body = signal_body();
                match table {
                    0 => module.functions.push(body),
                    1 => module.class_methods.push(body),
                    2 => module.closures.push(body),
                    3 => module.fiber_wrappers.push(body),
                    4 => module.callback_wrappers.push(body),
                    5 => module.extern_callback_trampolines.push(body),
                    _ => module.runtime_callable_invokers.push(body),
                }
                let shared = SharedCodegenState::default();
                let facts = shared.module_runtime_facts(&module);
                assert!(facts.pcntl_async_signals, "{target}, table {table}");
                assert!(facts.pcntl_signal_handlers, "{target}, table {table}");
                assert_eq!(facts.backtrace, crate::codegen::frame::module_uses_backtrace(&module));
            }
        }
    }

    /// An exception-only module keeps frame readers without enabling signal polls.
    #[test]
    fn module_runtime_facts_preserve_exception_backtraces() {
        let mut module = Module::new(Target::parse("linux-x86_64").unwrap());
        let mut function = Function::new("throw_feature".into(), IrType::Void, PhpType::Void);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        builder.emit(Op::ThrowError, Vec::new(), None, IrType::Void, PhpType::Void, Ownership::NonHeap);
        builder.terminate(Terminator::Return { value: None });
        module.functions.push(function);
        let shared = SharedCodegenState::default();
        let facts = shared.module_runtime_facts(&module);
        assert!(facts.backtrace);
        assert!(!facts.pcntl_async_signals);
        assert!(!facts.pcntl_signal_handlers);
        // Literal-only wrapper snapshots must reuse the original source-body facts.
        let mut wrapper = module.clone();
        wrapper.data.intern_string("wrapper literal");
        assert_eq!(shared.module_runtime_facts(&wrapper), facts);
    }

    /// Separate module emissions never inherit another program's signal requirements.
    #[test]
    fn module_runtime_facts_are_scoped_to_one_emission() {
        let plain = Module::new(Target::parse("linux-x86_64").unwrap());
        let plain_shared = SharedCodegenState::default();
        assert_eq!(plain_shared.module_runtime_facts(&plain), ModuleRuntimeFacts {
            pcntl_async_signals: false, pcntl_signal_handlers: false, backtrace: false,
            cleanup_cannot_call_php: true,
        });
        let mut signal = plain.clone();
        signal.functions.push(signal_body());
        let signal_shared = SharedCodegenState::default();
        assert!(signal_shared.module_runtime_facts(&signal).pcntl_async_signals);
        assert!(!plain_shared.module_runtime_facts(&plain).pcntl_async_signals);
    }
}

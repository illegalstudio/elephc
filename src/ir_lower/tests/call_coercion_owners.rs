//! Purpose:
//! Pins unwind registration for implicit call-argument coercions on every target.
//!
//! Called from:
//! - The AST-to-EIR unit test module.
//!
//! Key details:
//! - Fixtures declare `Closure` parameters, which keep the descriptor ABI these tests pin; a
//!   declared `callable` keeps the PHP value it receives instead (`PhpType::DeclaredCallable`).
//! - Backend-created boxes are not EIR local owners and need their own cleanup records.
//! - String loads from widened slots retire copies without consuming concrete local borrows.

/// Bare object parameters accept Mixed instances without asking for an empty class name.
#[test]
fn mixed_to_bare_object_arguments_check_the_object_tag_on_every_target() {
    let source = r#"<?php
class BareObjectArgumentNode {}
function acceptBareObjectArgument(object $node): string { return get_class($node); }
function passBareObjectArgument(mixed $node): string { return acceptBareObjectArgument($node); }
echo passBareObjectArgument(new BareObjectArgumentNode());
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        let function = module.functions.iter().find(|function| function.name == "passBareObjectArgument").unwrap();
        assert!(function.instructions.iter().any(|inst| inst.op == crate::ir::Op::TypePredicate
            && inst.immediate == Some(crate::ir::Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object))),
            "{target}: a bare object boundary must inspect the runtime object tag");
        assert!(!function.instructions.iter().any(|inst| inst.op == crate::ir::Op::InstanceOf
            && matches!(inst.immediate, Some(crate::ir::Immediate::Data(id))
                if module.data.strings[id.as_raw() as usize].is_empty())),
            "{target}: a bare object hint must not look up an empty class");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Follows ownership-only forwarding while preserving the underlying producer identity.
fn ownership_forwarding_source(
    function: &crate::ir::Function,
    mut value: crate::ir::ValueId,
) -> crate::ir::ValueId {
    use crate::ir::{Op, ValueDef};

    loop {
        let Some(metadata) = function.value(value) else {
            return value;
        };
        let ValueDef::Instruction { inst, .. } = metadata.def else {
            return value;
        };
        let Some(producer) = function.instruction(inst) else {
            return value;
        };
        if !matches!(producer.op, Op::Acquire | Op::Borrow | Op::Move) {
            return value;
        }
        let Some(source) = producer.operands.first().copied() else {
            return value;
        };
        value = source;
    }
}

/// Verifies that one final root slot protects an ownership-equivalent operand across its call.
fn assert_final_operand_root_spans_call(
    function: &crate::ir::Function,
    call_index: usize,
    operand: crate::ir::ValueId,
    target: &str,
    detail: &str,
) -> crate::ir::LocalSlotId {
    use crate::ir::{Immediate, Op};

    let roots = function
        .instructions
        .iter()
        .enumerate()
        .filter_map(|(store_index, store)| {
            let Some(Immediate::LocalSlot(slot)) = store.immediate.as_ref() else {
                return None;
            };
            if store.op != Op::StoreLocal || store_index >= call_index {
                return None;
            }
            let stored = *store.operands.first()?;
            if ownership_forwarding_source(function, stored)
                != ownership_forwarding_source(function, operand)
            {
                return None;
            }
            let push = function.instructions.iter().enumerate().find_map(|(index, inst)| {
                (index > store_index
                    && index < call_index
                    && inst.op == Op::PushCallOperandOwner
                    && inst.immediate == Some(Immediate::LocalSlot(*slot)))
                .then_some(index)
            })?;
            let pop = function.instructions.iter().enumerate().find_map(|(index, inst)| {
                (index > call_index
                    && inst.op == Op::PopCallOperandOwner
                    && inst.immediate == Some(Immediate::LocalSlot(*slot)))
                .then_some(index)
            })?;
            let release = function.instructions.iter().enumerate().find_map(|(index, inst)| {
                (index > pop
                    && inst.op == Op::ReleaseLocalSlot
                    && inst.immediate == Some(Immediate::LocalSlot(*slot)))
                .then_some(index)
            })?;
            Some((*slot, stored, push, pop, release))
        })
        .collect::<Vec<_>>();
    assert_eq!(roots.len(), 1, "{target}: {detail} must have one final root slot");
    let (slot, stored, push, pop, release) = roots[0];
    assert!(push < call_index && call_index < pop && pop < release, "{target}: {detail}");
    assert_eq!(function.instructions.iter().filter(|inst| {
        inst.op == Op::StoreLocal
            && inst.immediate == Some(Immediate::LocalSlot(slot))
            && inst.operands == [stored]
    }).count(), 1, "{target}: {detail} final root value must be stored once");
    for op in [Op::PushCallOperandOwner, Op::PopCallOperandOwner, Op::ReleaseLocalSlot] {
        assert_eq!(function.instructions.iter().filter(|inst| {
            inst.op == op && inst.immediate == Some(Immediate::LocalSlot(slot))
        }).count(), 1, "{target}: {detail} must contain one {op:?}");
    }
    assert!(!function.instructions.iter().any(|inst| {
        inst.op == Op::Release && (inst.operands == [operand] || inst.operands == [stored])
    }), "{target}: {detail} final rooted SSA must not also be released directly");
    slot
}

/// Merged callable storage is extracted and rooted before positional, named and spread calls.
fn merged_callable_parameters_have_owned_descriptor_storage(target: &str) {
    use crate::ir::{Op, Ownership};
    use crate::types::PhpType;
    let source = r#"<?php
function callableFirst(): int { return 1; }
function callableSecond(): int { return 2; }
function consumeMergedCallback(Closure $callback, int $suffix): int { return $callback() + $suffix; }
function invokeMergedCallback(int $choice, string $code): void {
    $callback = $choice > 0 ? callableFirst(...) : callableSecond(...);
    eval($code);
    echo consumeMergedCallback($callback, 10);
    echo consumeMergedCallback(suffix: 20, callback: $callback);
    echo consumeMergedCallback(...[$callback, 30]);
}
invokeMergedCallback($argc, "");
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let function = module.functions.iter().find(|f| f.name == "invokeMergedCallback").unwrap();
    let extractions: Vec<_> = function.instructions.iter().filter(|inst| {
        // Boxed callable storage is NORMALIZED, not merely unboxed (`unbox_callable_param_storage`):
        // a bare unbox read `null` or `42` as a descriptor pointer and segfaulted on first call.
        inst.op == Op::NormalizeCallable && inst.result_php_type == PhpType::Callable
    }).collect();
    assert_eq!(extractions.len(), 3, "{target}: every call surface must repair the callable ABI");
    for extraction in extractions {
        let value = extraction.result.unwrap();
        assert_eq!(function.value(value).unwrap().ownership, Ownership::Owned, "{target}");
        let extraction_index = function.instructions.iter().position(|inst| {
            inst.result == Some(value)
        }).unwrap();
        let call_index = function.instructions.iter().enumerate().skip(extraction_index + 1)
            .find_map(|(index, inst)| (inst.op == Op::Call).then_some(index))
            .expect("the extracted descriptor must be followed by its call");
        let operand = function.instructions[call_index].operands[0];
        let mut source = operand;
        loop {
            let crate::ir::ValueDef::Instruction { inst, .. } =
                function.value(source).unwrap().def
            else {
                break;
            };
            let producer = function.instruction(inst).unwrap();
            if !matches!(producer.op, Op::Acquire | Op::Borrow) {
                break;
            }
            source = producer.operands[0];
        }
        assert_eq!(source, value, "{target}: final root must retain the extracted descriptor");
        assert_final_operand_root_spans_call(
            function,
            call_index,
            operand,
            target,
            "extracted callable descriptor",
        );
        assert_eq!(
            function
                .instructions
                .iter()
                .filter(|inst| inst.op == Op::Release && inst.operands == [value])
                .count(),
            1,
            "{target}: extracted descriptor must transfer exactly once into its final root",
        );
    }
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    assert!(asm.contains("__rt_mixed_unbox"), "{target}");
}

/// Gives each supported target its own normal CI timeout and failure attribution.
macro_rules! merged_callable_target_case {
    ($name:ident, $target:literal) => {
        /// Verifies merged callable descriptor storage and unwind roots on one target.
        #[test]
        fn $name() { merged_callable_parameters_have_owned_descriptor_storage($target); }
    };
}

merged_callable_target_case!(merged_callable_parameters_owned_macos_aarch64, "macos-aarch64");
merged_callable_target_case!(merged_callable_parameters_owned_ios_arm64, "ios-arm64");
merged_callable_target_case!(merged_callable_parameters_owned_ios_sim_arm64, "ios-sim-arm64");
merged_callable_target_case!(merged_callable_parameters_owned_linux_aarch64, "linux-aarch64");
merged_callable_target_case!(merged_callable_parameters_owned_linux_x86_64, "linux-x86_64");

/// Statically resolved CUF, FCC and closure calls protect temporary arguments on every ABI.
#[test]
fn static_callable_arguments_have_unwind_roots_on_all_targets() {
    use crate::ir::Op;
    let source = r#"<?php
function consumeStaticArray(array $items): int { return count($items); }
function staticCufOwner(int $seed): int {
    return call_user_func("consumeStaticArray", [$seed]);
}
function staticFccOwner(int $seed): int {
    $callback = consumeStaticArray(...);
    return $callback([$seed]);
}
function staticClosureOwner(int $seed): int {
    $callback = function(array $items): int { return count($items); };
    return $callback([$seed]);
}
echo staticCufOwner($argc), staticFccOwner($argc), staticClosureOwner($argc);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["staticCufOwner", "staticFccOwner", "staticClosureOwner"] {
            let function = module.functions.iter().find(|f| f.name == name).unwrap();
            let call = function.instructions.iter().position(|inst| inst.op == Op::Call).unwrap();
            let operand = function.instructions[call].operands[0];
            assert_final_operand_root_spans_call(
                function,
                call,
                operand,
                target,
                &format!("{name} temporary array"),
            );
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Checks eval class-name ownership for one independently scheduled target.
fn assert_eval_class_name_results_release_bridge_cells_and_strings(target: &str) {
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    let source = r#"<?php
class BridgeNameBase {}
class BridgeNameChild extends BridgeNameBase {}
$source = 'return new BridgeNameChild();' . ' // ' . $argc;
$object = eval($source);
echo get_class($object), ":", get_parent_class($object);
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let mut lookups = 0;
    // Union parameter binding now lowers the prelude's exception-class constructors too;
    // those bodies call get_class for their diagnostics. This ownership assertion is about
    // the two eval results consumed by the user program.
    for function in module.functions.iter().filter(|function| function.flags.is_main) {
        for call in &function.instructions {
            if !matches!(call.immediate, Some(Immediate::RuntimeCall(
                RuntimeCallTarget::Function(RuntimeFnId::GetClass | RuntimeFnId::GetParentClass)
                | RuntimeCallTarget::ProfiledFunction {
                    target: RuntimeFnId::GetClass | RuntimeFnId::GetParentClass, ..
                }
            ))) { continue; }
            lookups += 1;
            assert!(function.instructions.iter().any(|inst| {
                inst.op == Op::Release && inst.operands == [call.result.unwrap()]
            }), "{target}: each native class-name result has a release");
        }
    }
    assert_eq!(lookups, 2, "{target}");
    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    // Only `main` is under test: the preludes the program pulls in (WeakMap, session, the
    // str_replace counters) call get_class on Mixed values themselves and own bridge calls.
    let calls: Vec<_> = asm
        .match_indices("__elephc_eval_object_class_name")
        .filter(|(offset, _)| {
            asm[..*offset]
                .lines()
                .rev()
                .find(|line| !line.starts_with([' ', '\t']) && line.ends_with(':'))
                // The main body's labels are scoped by its `{main}` name (`L_eir__main__...`).
                .is_some_and(|label| label.contains("eir__main_"))
        })
        .collect();
    assert_eq!(calls.len(), 2, "{target}: both Mixed operands must use the eval bridge");
    // get_class() is a plain string: the bridge string is detached, then its cell released.
    // get_parent_class() is `string|false` (f747fc2b69): its boxed bridge result is handed to the
    // result as is, and the `Op::Release` asserted above retires it.
    let (mut detached, mut transferred) = (0, 0);
    for (offset, _) in calls {
        let path = asm[offset..].split("eval_object_class_non_object").next().unwrap();
        assert!(!path.contains("__rt_mixed_box_bool"), "{target}: class names are not booleans");
        if let Some(persist) = path.find("__rt_str_persist") {
            let release = path.find("__rt_decref_mixed").expect("release bridge result cell");
            assert!(persist < release, "{target}: keep the copied bytes before releasing the cell");
            detached += 1;
        } else {
            assert!(!path.contains("__rt_decref_mixed"), "{target}: a transferred cell is not released here");
            transferred += 1;
        }
    }
    assert_eq!((detached, transferred), (1, 1), "{target}: one detached string, one boxed transfer");
}

/// Gives each supported target its own unchanged nextest timeout budget.
macro_rules! eval_class_name_target_test {
    ($name:ident, $target:literal) => {
        /// Eval class names release native strings and boxed bridge results on this target.
        #[test]
        fn $name() {
            assert_eval_class_name_results_release_bridge_cells_and_strings($target);
        }
    };
}

eval_class_name_target_test!(eval_class_name_results_release_macos_aarch64, "macos-aarch64");
eval_class_name_target_test!(eval_class_name_results_release_ios_arm64, "ios-arm64");
eval_class_name_target_test!(eval_class_name_results_release_ios_sim_arm64, "ios-sim-arm64");
eval_class_name_target_test!(eval_class_name_results_release_linux_aarch64, "linux-aarch64");
eval_class_name_target_test!(eval_class_name_results_release_linux_x86_64, "linux-x86_64");

/// Checks echo ownership for one target without combining five compiler cycles in one test.
fn assert_echo_string_read_owners_for_target(target: &str) {
    use crate::ir::{Immediate, Op};
    use crate::types::PhpType;
    let source = r#"<?php
class EchoStringName {}
$source = 'return new EchoStringName(); // ' . $argc;
for ($i = 0; $i < 2; $i++) {
    $object = eval($source);
    $name = get_class($object);
    echo $name;
    unset($name, $object);
}
function echoConcreteString(string $text): void { echo $text, $text; }
echoConcreteString("borrowed");
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let mut detached_reads = 0;
    let mut borrowed_reads = 0;
    for function in &module.functions {
        for echo in function.instructions.iter().filter(|inst| inst.op == Op::EchoValue) {
            let value = echo.operands[0];
            let Some(load) = function.instructions.iter().find(|inst| inst.result == Some(value)) else {
                continue;
            };
            if load.op != Op::LoadLocal || load.result_php_type != PhpType::Str { continue; }
            let Some(Immediate::LocalSlot(slot)) = load.immediate else { continue; };
            let released = function.instructions.iter().any(|inst| {
                inst.op == Op::Release && inst.operands == [value]
            });
            if function.locals[slot.as_raw() as usize].php_type.codegen_repr() == PhpType::Mixed {
                detached_reads += 1;
                assert!(released, "{target}: a widened string read owns its detached copy");
            } else if function.name == "echoConcreteString" {
                borrowed_reads += 1;
                assert!(!released, "{target}: concrete string reads must retain their caller owner");
            }
        }
    }
    assert!(detached_reads > 0 && borrowed_reads > 0, "{target}: both storage paths must be exercised");
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
}

/// Echo retires widened reads and preserves concrete borrows on macOS AArch64.
#[test]
fn echo_retires_widened_string_reads_but_preserves_concrete_borrows_macos_aarch64() {
    assert_echo_string_read_owners_for_target("macos-aarch64");
}

/// Echo retires widened reads and preserves concrete borrows on iOS devices.
#[test]
fn echo_retires_widened_string_reads_but_preserves_concrete_borrows_ios_arm64() {
    assert_echo_string_read_owners_for_target("ios-arm64");
}

/// Echo retires widened reads and preserves concrete borrows on the iOS Simulator.
#[test]
fn echo_retires_widened_string_reads_but_preserves_concrete_borrows_ios_sim_arm64() {
    assert_echo_string_read_owners_for_target("ios-sim-arm64");
}

/// Echo retires widened reads and preserves concrete borrows on Linux AArch64.
#[test]
fn echo_retires_widened_string_reads_but_preserves_concrete_borrows_linux_aarch64() {
    assert_echo_string_read_owners_for_target("linux-aarch64");
}

/// Echo retires widened reads and preserves concrete borrows on Linux x86_64.
#[test]
fn echo_retires_widened_string_reads_but_preserves_concrete_borrows_linux_x86_64() {
    assert_echo_string_read_owners_for_target("linux-x86_64");
}

/// Class-name metadata cannot keep a boxed object read alive after introspection finishes.
#[test]
fn class_name_lookups_retire_boxed_read_arguments_on_all_targets() {
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    let source = r#"<?php
class NameOwnerBase {}
class NameOwnerChild extends NameOwnerBase {}
function inspectNameOwner(array $items): string {
    return get_class($items[0]) . ":" . get_parent_class($items[0]);
}
echo inspectNameOwner([new NameOwnerChild()]);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|f| f.name == "inspectNameOwner").unwrap();
        for operation in [RuntimeFnId::GetClass, RuntimeFnId::GetParentClass] {
            let call = function.instructions.iter().find(|inst| match inst.immediate {
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(id)
                    | RuntimeCallTarget::ProfiledFunction { target: id, .. })) => id == operation,
                _ => false,
            }).unwrap();
            assert!(function.instructions.iter().any(|inst| {
                inst.op == Op::Release && inst.operands == [call.operands[0]]
            }), "{target}: {operation:?} must retire its boxed argument");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// The normalizer's tag dispatch must reach its arms from ANY distance on AArch64.
///
/// `b.cond` encodes a ±1 MiB displacement there. The normalizer emits one arm per callable
/// target in the program, so on a large program the distance from the tag compare to its arm
/// exceeds that and the ASSEMBLER rejects the whole translation unit:
///
/// ```text
/// error: fixup value out of range
///     b.eq L_eir__eir_callable_argument_normalizer_mixed_callable_value_array_33079
/// ```
///
/// Nothing wrong is emitted — the build simply stops, on a program the user has every right
/// to write. MEASURED on a two-class fixture whose only unusual feature is an `eval()`:
/// 2.0M lines of assembly and that error. The entire `codegen::eval` group failed this way,
/// and CI never noticed because it excludes `codegen::eval` on every runner.
///
/// The form asserted here is the one `codegen::stack_guard` already documents: keep the
/// CONDITIONAL branch local, jumping over an unconditional `b`, which reaches ±128 MiB and
/// takes linker veneers past that.
///
/// A SMALL FIXTURE CANNOT SHOW THE OVERFLOW, which is why this asserts the FORM rather than
/// compiling something a megabyte long. A test that needed 1 MiB of dispatch to fail would
/// be too slow to keep, and would stop failing the moment the arm layout shifted.
///
/// x86_64 keeps the plain `je`: it takes a rel32 and reaches ±2 GiB, so the extra jump would
/// be pure cost.
#[test]
fn the_normalizer_dispatch_branches_survive_any_distance() {
    let source = r#"<?php
class FarBranchInvokable { public function __invoke(): void { echo "called"; } }
class FarBranchTarget { public function run(): void { echo "ran"; } }
function farBranchConsume(Closure $callback): void { $callback(); }
function farBranchDispatch(mixed $target, mixed $callback): void { $target($callback); }
farBranchDispatch(farBranchConsume(...), new FarBranchInvokable());
farBranchDispatch(farBranchConsume(...), [new FarBranchTarget(), 'run']);
"#;
    for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let normalizer = asm
            .split_once("_eir_callable_argument_normalizer:\n")
            .expect("the normalizer must be emitted")
            .1;
        let dispatch: String = normalizer
            .lines()
            .take_while(|line| !line.contains("mixed_callable_value_not_callable"))
            .collect::<Vec<_>>()
            .join("\n");

        if target == "linux-x86_64" {
            // The point on x86_64 is that it is NOT paying for the workaround: `jcc` takes a
            // rel32 and reaches ±2 GiB, so the inverted-branch-over-a-jump form would be
            // pure cost. Its absence is the assertion; asserting the presence of a `je`
            // would pin the dispatch's instruction selection, which is not what this test
            // is about.
            assert!(
                !dispatch.contains("b.ne "),
                "{target}: x86_64 emitted the AArch64 long-distance form:\n{dispatch}"
            );
            continue;
        }
        assert!(
            !dispatch.contains("b.eq L_eir__eir_callable_argument_normalizer_mixed_callable_value_"),
            "{target}: a dispatch arm is reached by a bare `b.eq`, which cannot span 1 MiB:\n{dispatch}"
        );
        assert!(
            dispatch.contains("b.ne "),
            "{target}: the long-distance form inverts the condition over an unconditional \
             branch; neither is present:\n{dispatch}"
        );
    }
}

/// Descriptor-only invocations emit one complete normalizer without requiring the eval bridge.
#[test]
fn callable_argument_normalizer_is_emitted_once_on_all_targets() {
    let source = r#"<?php
class CallableArgumentObject { public function __invoke(): void { echo "called"; } }
function consumeCallableArgument(Closure $callback): void { $callback(); }
function dispatchCallableArgument(mixed $target, mixed $callback): void {
    $target($callback);
    $target(callback: $callback);
}
dispatchCallableArgument(consumeCallableArgument(...), new CallableArgumentObject());
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let dispatch = module.functions.iter().find(|f| f.name == "dispatchCallableArgument").unwrap();
        assert_eq!(dispatch.params[0].php_type, crate::types::PhpType::Mixed,
            "{target}: callback validation must run through the runtime descriptor boundary");
        let output = crate::codegen::generate_user_asm_from_ir_with_options_and_features(
            &module,
            false,
            false,
            crate::codegen::Instrumentation::Off,
            false,
            false,
            false,
            crate::codegen::Emit::Executable,
            &crate::fast_hash::FastMap::default(),
            true,
            false,
            crate::codegen::WebIsolation::Worker,
            None,
        )
        .unwrap();
        assert!(
            output.handler_state,
            "{target}: generated handler wrappers must reach the runtime"
        );
        assert!(
            output.object_clone,
            "{target}: generated clone wrappers must reach the runtime"
        );
        let asm = output.asm.into_string();
        assert_eq!(asm.matches("_eir_callable_argument_normalizer:").count(), 1, "{target}");
        let normalizer = asm.split_once("_eir_callable_argument_normalizer:\n").unwrap().1;
        let descriptor_label = normalizer.lines().find(|line| {
            line.trim_end().ends_with(':') && line.contains("mixed_callable_value_descriptor_")
        }).expect("the normalizer must have an existing-descriptor branch");
        let descriptor_branch: Vec<_> = normalizer.split_once(descriptor_label).unwrap().1.lines()
            .take_while(|line| !line.trim_end().ends_with(':')).collect();
        assert_eq!(descriptor_branch.iter().filter(|line| {
            let line = line.trim_start();
            (line.starts_with("bl ") || line.starts_with("call ")) && line.contains("__rt_incref")
        }).count(), 1, "{target}: the existing descriptor acquires exactly one owner");
        assert!(asm.contains("__rt_throw_current"), "{target}: invalid callbacks remain catchable");
        assert!(!asm.contains("__elephc_eval_dynamic_callable_invoker"), "{target}: no eval dependency");
    }
}

/// Temporary callables stay unwind-rooted while alias returns transfer their existing owner.
#[test]
fn user_callable_argument_owners_are_unwind_visible_on_all_targets() {
    use crate::ir::Op;
    let source = r#"<?php
function runOwnedCallback(Closure $callback): void { $callback(); }
function runStringCallback(Closure $callback): string { return $callback(); }
function preserveCallback(Closure $callback): Closure { return $callback; }
function callbackOwnerCaller(int $seed): void {
    runOwnedCallback(function() use ($seed): void { echo $seed; });
}
function callbackStringCaller(int $seed): string {
    return runStringCallback(function() use ($seed): string { return (string) $seed; });
}
function callbackAliasCaller(int $seed): Closure {
    return preserveCallback(function() use ($seed): void { echo $seed; });
}
callbackOwnerCaller($argc);
echo callbackStringCaller($argc);
$callback = callbackAliasCaller($argc);
$callback();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for (name, detail) in [
            ("callbackOwnerCaller", "owned callback argument"),
            ("callbackStringCaller", "callable argument independent from string result"),
        ] {
            let owner = module.functions.iter().find(|f| f.name == name).unwrap();
            let call = owner.instructions.iter().position(|inst| inst.op == Op::Call).unwrap();
            assert_final_operand_root_spans_call(
                owner,
                call,
                owner.instructions[call].operands[0],
                target,
                detail,
            );
        }
        // Changed invariant (branch commit 7a0f5064d3, `returned_parameter_has_independent_owner`):
        // `preserveCallback` returns its by-value `callable` parameter through
        // `acquire_borrowed_return_value`, so the result owns a reference of its own and the
        // caller roots, detaches and releases the argument exactly as for a non-aliasing callee.
        // Before, the pin was only detached (`PopCallOperandOwner` + `UnsetLocal`, no
        // `ReleaseLocalSlot`) because the argument's owner was transferred to the alias result.
        let alias = module.functions.iter().find(|f| f.name == "callbackAliasCaller").unwrap();
        let call_index = alias.instructions.iter().position(|inst| inst.op == Op::Call).unwrap();
        assert_final_operand_root_spans_call(
            alias,
            call_index,
            alias.instructions[call_index].operands[0],
            target,
            "callable argument returned (re-acquired) by the callee",
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        // The descriptor record link is the out-of-line `__rt_call_operand_link_descriptor` helper.
        assert!(asm.contains("__rt_call_operand_link_descriptor") || asm.contains("__rt_call_operand_push_descriptor"), "{target}");
    }
}

/// Callee-owned array parameters remain rooted even when opaque dispatch makes return aliasing unknown.
#[test]
fn owned_shadow_arguments_have_unwind_roots_with_unknown_results_on_all_targets() {
    use crate::ir::{Op, ValueDef};
    let source = r#"<?php
function invokeShadowTarget(Closure $target, array $arguments): mixed {
    return call_user_func_array($target, $arguments);
}
function shadowArgumentCaller(Closure $target): mixed {
    return invokeShadowTarget($target, [["value" => "kept"]]);
}
function retainLaterCallback(array $items, Closure $callback): Closure { return $callback; }
function laterCallbackCaller(int $seed): Closure {
    return retainLaterCallback([$seed], function() use ($seed): void { echo $seed; });
}
function countShadowArgument(array $value): int { return count($value); }
echo shadowArgumentCaller(countShadowArgument(...));
$callback = laterCallbackCaller($argc);
$callback();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["shadowArgumentCaller", "laterCallbackCaller"] {
            let function = module.functions.iter().find(|f| f.name == name).unwrap();
            let call = function.instructions.iter().position(|inst| inst.op == Op::Call).unwrap();
            let array_operand_index = if name == "shadowArgumentCaller" { 1 } else { 0 };
            let slot = assert_final_operand_root_spans_call(
                function,
                call,
                function.instructions[call].operands[array_operand_index],
                target,
                &format!("{name} owned array argument"),
            );
            assert_ne!(function.locals[slot.as_raw() as usize].php_type.codegen_repr(), crate::types::PhpType::Callable,
                "{target}: raw callable passthrough must retain its transfer contract");
            if name == "laterCallbackCaller" {
                let callback = function.instructions[call].operands[1];
                // The callback reaches the call through an `acquire` of the freshly built closure.
                let mut source = callback;
                let producer = loop {
                    let ValueDef::Instruction { inst, .. } = function.value(source).unwrap().def else {
                        panic!("missing callback source");
                    };
                    let inst = function.instruction(inst).unwrap();
                    if matches!(inst.op, Op::Acquire | Op::Borrow | Op::Move) {
                        source = inst.operands[0];
                    } else {
                        break inst.op;
                    }
                };
                assert_eq!(producer, Op::ClosureNew, "{target}");
                assert!(!function.instructions.iter().any(|instruction| {
                    instruction.op == Op::Release && instruction.operands == [callback]
                }), "{target}: rooting parameter zero must not consume the returned callback");
            }
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Static type-name results cannot keep an owned boxed read alive through argument-alias suppression.
#[test]
fn gettype_releases_boxed_read_arguments_on_all_targets() {
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    let source = r#"<?php
function boxedTypeName(array $items): string { return gettype($items[0]); }
echo boxedTypeName([$argc]);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|f| f.name == "boxedTypeName").unwrap();
        let call = function.instructions.iter().find(|instruction| matches!(
            instruction.immediate,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::Gettype)))
            | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                target: RuntimeFnId::Gettype, ..
            }))
        )).unwrap();
        assert!(function.instructions.iter().any(|instruction| {
            instruction.op == Op::Release && instruction.operands == [call.operands[0]]
        }), "{target}: the inspected boxed read must be retired");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Regex literal callbacks use the same descriptor adapter as dynamic names on every target.
#[test]
fn regex_literal_callbacks_adapt_raw_match_arrays_on_all_targets() {
    let source = r#"<?php
function literalRegexArray(array $matches): string { return "M" . count($matches); }
echo preg_replace_callback('/[A-Z]/', 'literalRegexArray', 'AB');
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(asm.contains("preg_replace_descriptor_callback_wrapper"), "{target}");
        assert!(asm.contains("__rt_callable_invoke"), "{target}");
    }
}

/// Retyping a binding retires its old slot without turning earlier string reads into boxed detaches.
#[test]
fn retyped_string_consumers_preserve_concrete_slot_owners_on_all_targets() {
    use crate::ir::{Immediate, Op, ValueDef};
    use crate::types::PhpType;
    let source = r#"<?php
function widenedStringReaders(int $seed): int {
    $value = str_repeat("x", $seed);
    $copy = $value;
    $length = strlen($value);
    $same = $value === $copy;
    $value = 42;
    unset($copy);
    return $length + ($same ? 1 : 0);
}
function borrowedStringReader(string $value): int { return strlen($value); }
echo widenedStringReaders($argc), borrowedStringReader("x");
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|f| f.name == "widenedStringReaders").unwrap();
        let mut concrete_loads = 0;
        for instruction in &function.instructions {
            if instruction.op != Op::LoadLocal || instruction.result_php_type != PhpType::Str { continue; }
            let Some(Immediate::LocalSlot(slot)) = instruction.immediate else { continue; };
            assert_eq!(function.locals[slot.as_raw() as usize].php_type.codegen_repr(), PhpType::Str,
                "{target}: earlier reads must keep their concrete string storage");
            concrete_loads += 1;
        }
        assert!(concrete_loads >= 2, "{target}: fixture must exercise concrete string reads");
        assert!(function.instructions.iter().any(|instruction| {
            instruction.op == Op::ZeroLocalSlot && matches!(instruction.immediate,
                Some(Immediate::LocalSlot(slot))
                    if function.locals[slot.as_raw() as usize].php_type.codegen_repr() == PhpType::Str)
        }), "{target}: retiring a string binding must clear its original owner slot");
        let borrowed = module.functions.iter().find(|f| f.name == "borrowedStringReader").unwrap();
        for instruction in &borrowed.instructions {
            if instruction.op != Op::Release { continue; }
            let source = borrowed.value(instruction.operands[0]).unwrap();
            let ValueDef::Instruction { inst, .. } = source.def else { continue; };
            assert_ne!(borrowed.instruction(inst).unwrap().op, Op::LoadLocal,
                "{target}: a concrete string parameter remains borrowed");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Two implicit array boxes receive paired records around the native call on every supported ABI.
#[test]
fn implicit_array_argument_boxes_have_unwind_records_on_all_targets() {
    use crate::ir::Op;

    let source = r#"<?php
function coercionTarget(array $left, array $right): int { return count($left) + count($right); }
function coercionCaller(int $seed): int {
    $left = [$seed];
    $right = ["key" => $seed];
    return coercionTarget($left, $right);
}
echo coercionCaller($argc);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let caller = module.functions.iter().find(|function| function.name == "coercionCaller").unwrap();
        let insertion = caller.instructions.iter()
            .position(|inst| matches!(inst.op, Op::HashSet | Op::HashSetValue)).unwrap();
        let construction_pushes_before = caller.instructions[..=insertion].iter()
            .filter(|inst| inst.op == Op::PushCallOperandOwner).count();
        let construction_end = if construction_pushes_before == 0 {
            // `["key" => $seed]` has no entry that can throw: it is built in the direct form, with
            // no construction root (`lower_assoc_array_literal_direct`), so call evaluation starts
            // right after its insertion.
            insertion
        } else {
            let construction_end = caller.instructions.iter().enumerate().skip(insertion + 1)
                .find(|(_, inst)| inst.op == Op::PopCallOperandOwner).unwrap().0;
            let construction = &caller.instructions[..=construction_end];
            let construction_pushes = construction.iter()
                .filter(|inst| inst.op == Op::PushCallOperandOwner).collect::<Vec<_>>();
            assert_eq!(construction_pushes.len(), 1, "{target}: source hash has one construction root");
            assert_eq!(construction_pushes[0].immediate, caller.instructions[construction_end].immediate,
                "{target}: construction retires its own published root before call evaluation");
            construction_end
        };
        let arguments = &caller.instructions[construction_end + 1..];
        assert_eq!(arguments.iter().filter(|inst| inst.op == Op::PushCallOperandOwner).count(),
            3, "{target}: the earlier source array has an evaluation root and both have final roots");
        assert_eq!(arguments.iter().filter(|inst| inst.op == Op::PopCallOperandOwner).count(),
            3, "{target}: source evaluation and final roots must be detached");
        let call_index = caller.instructions.iter().position(|inst| inst.op == Op::Call).unwrap();
        let operands = &caller.instructions[call_index].operands;
        assert_eq!(operands.len(), 2, "{target}: both source array operands reach the call");
        let left = assert_final_operand_root_spans_call(caller, call_index, operands[0], target, "left array");
        let right = assert_final_operand_root_spans_call(caller, call_index, operands[1], target, "right array");
        assert_ne!(left, right, "{target}: each array has its own final root");
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let body = asm.split_once("@fn name=coercionCaller ").unwrap().1
            .split_once("@endfn name=coercionCaller").unwrap().0;
        let (construction, body) = body.split_once("op=hash_set").unwrap();
        assert_eq!(construction.matches("publish temporary call operand owner").count(), 0,
            "{target}: the constant source hash is built without a construction root");
        let invoke = body.lines().find(|line| {
            let line = line.trim_start();
            (line.starts_with("bl ") || line.starts_with("call ")) && line.contains("coercionTarget")
        }).unwrap_or_else(|| panic!("{target}: missing native call in {body}"));
        let (before, after) = body.split_once(invoke).unwrap();
        // One evaluation root protects the earlier source argument, two final EIR roots span
        // the call, and two backend roots protect the implicit Mixed boxes.
        assert_eq!(before.matches("publish temporary call operand owner").count(), 5, "{target}: {body}");
        assert_eq!(after.matches("detach temporary call operand owner").count(), 4, "{target}: {body}");
        assert!(!after.contains("publish temporary call operand owner"),
            "{target}: every temporary owner must already be published before the call");
    }
}

/// A named-argument call whose declared object parameter is fed a gradual operand roots the
/// evaluated operands before the nominal guard runs: the guard can throw `TypeError`, and the
/// fresh array bound by name earlier must be in the unwind ledger then.
#[test]
fn reordered_operands_are_rooted_before_a_nominal_parameter_guard() {
    use crate::ir::Op;
    let source = r#"<?php
class RootedFoo {}
function rootedMake(): array { return [1, 2, 3]; }
function rootedTarget(RootedFoo $a, array $b): int { return count($b); }
function rootedCaller(array $values): int {
    return rootedTarget(b: rootedMake(), a: $values[0]);
}
echo rootedCaller([new RootedFoo()]);
"#;
    let module = super::lower_source_at(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
    );
    let function = module.functions.iter().find(|f| f.name == "rootedCaller").unwrap();
    let make = function
        .instructions
        .iter()
        .position(|inst| inst.op == Op::Call)
        .expect("rootedMake() is called");
    assert!(
        function.instructions[make..]
            .iter()
            .any(|inst| inst.op == Op::PushCallOperandOwner),
        "the evaluated operands of the reordered call must be rooted before its guards"
    );
}

/// A positional call whose declared object parameter receives an object of a subclass the
/// checker already knows is accepted emits no nominal guard, so it must not publish its operands
/// in the unwind chain for one either: the synthesized `Acquire` pins of
/// `coerce_operands_to_params` (span `0:0`) cost every such call a retain/release round trip per
/// argument (about 170 instructions on a method call taking a typed receiver and a boxed literal).
#[test]
fn an_accepted_subclass_operand_is_not_pinned_for_a_guard_that_is_not_emitted() {
    use crate::ir::Op;
    let source = r#"<?php
class PinBase {}
class PinLeaf extends PinBase {}
function pinTarget(PinBase $a, mixed $v): void {}
function pinCaller(PinLeaf $leaf): void {
    pinTarget($leaf, "12");
}
pinCaller(new PinLeaf());
"#;
    let module = super::lower_source_at(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
    );
    let function = module.functions.iter().find(|f| f.name == "pinCaller").unwrap();
    let synthesized_pins = function
        .instructions
        .iter()
        .filter(|inst| inst.op == Op::Acquire && inst.span.map_or(true, |span| span.line == 0))
        .count();
    assert_eq!(
        synthesized_pins, 0,
        "no parameter guard is emitted for an accepted subclass operand, so nothing is pinned for one"
    );
}

/// An argument followed only by literals is not pinned for the evaluation of the later ones.
///
/// Evaluating a literal runs no code and cannot free the earlier operand, so the evaluation pin (a
/// retain, a slot store, a push, a pop and a release) protected nothing. An argument followed by a
/// call keeps its pin, because that call can run arbitrary PHP code.
#[test]
fn an_argument_followed_only_by_literals_has_no_evaluation_pin() {
    use crate::ir::{Immediate, Op};
    let source = r#"<?php
class LitBase {}
class LitLeaf extends LitBase {}
function litTarget(LitBase $a, mixed $v): void {}
function litOther(): int { return 1; }
function litPlain(): void {
    $leaf = new LitLeaf();
    litTarget($leaf, "12");
}
function litCall(): void {
    $leaf = new LitLeaf();
    litTarget2($leaf, litOther());
}
function litTarget2(LitBase $a, int $v): void {}
litPlain();
litCall();
"#;
    let module = super::lower_source_at(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
    );
    let pins = |name: &str| {
        module
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .instructions
            .iter()
            .filter(|inst| inst.op == Op::Acquire && inst.immediate == Some(Immediate::Bool(true)))
            .count()
    };
    assert_eq!(pins("litPlain"), 0, "a literal after the argument cannot free it");
    assert!(pins("litCall") >= 1, "a call after the argument can free it, so it stays pinned");
}

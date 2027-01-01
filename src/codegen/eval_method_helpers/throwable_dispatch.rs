//! Purpose:
//! Selects the classes whose Throwable accessors the eval method bridge answers itself, and
//! emits the class-id and method-name dispatch that reaches the shared accessor bodies.
//!
//! Called from:
//! - `super::emit_eval_method_helpers()` and the per-architecture method-call emitters.
//!
//! Key details:
//! - The accessors of `Exception` and `Error` are final and have no emitted body to call, so every
//!   class inheriting them is covered: builtin, prelude and program-declared alike.
//! - Selection follows the implementing class of each accessor. An accessor another class
//!   implements (`PDOException::getCode()`, a `__toString()` override) keeps its compiled method.
//! - `$message` and `$code` keep one offset in compact and ordinary Throwable objects; the runtime
//!   helpers behind the other accessors resolve the layout themselves.

use std::collections::BTreeMap;

use super::*;

/// Classes that inherit the same set of builtin accessors, so they share one name dispatch.
pub(super) struct ThrowableDispatchGroup {
    class_ids: Vec<u64>,
    accessors: Vec<(&'static str, &'static str)>,
}

/// Returns every accessor the bridge can answer as (method key, shared body label).
fn accessor_bodies() -> impl Iterator<Item = (&'static str, &'static str)> {
    [
        ("getmessage", BUILTIN_THROWABLE_GET_MESSAGE_LABEL),
        ("getcode", BUILTIN_THROWABLE_GET_CODE_LABEL),
        ("getprevious", BUILTIN_THROWABLE_GET_PREVIOUS_LABEL),
        ("gettrace", BUILTIN_THROWABLE_GET_TRACE_LABEL),
    ]
    .into_iter()
    .chain(BUILTIN_THROWABLE_RUNTIME_METHODS.into_iter().map(|(method, label, _, _)| (method, label)))
}

/// Groups the module's Throwable classes by the accessors they inherit from `Exception` or `Error`.
pub(super) fn collect_groups(module: &Module) -> Vec<ThrowableDispatchGroup> {
    let mut groups: BTreeMap<Vec<(&'static str, &'static str)>, Vec<u64>> = BTreeMap::new();
    for class_info in module.class_infos.values() {
        let accessors = accessor_bodies()
            .filter(|(method, _)| {
                class_info
                    .method_impl_classes
                    .get(*method)
                    .is_some_and(|owner| matches!(owner.as_str(), "Exception" | "Error"))
            })
            .collect::<Vec<_>>();
        if !accessors.is_empty() {
            groups.entry(accessors).or_default().push(class_info.class_id);
        }
    }
    groups
        .into_iter()
        .map(|(accessors, mut class_ids)| {
            class_ids.sort_unstable();
            ThrowableDispatchGroup { class_ids, accessors }
        })
        .collect()
}

/// Emits the dispatch: a matching class id enters its group's name comparisons, and a receiver or
/// method no group answers falls through to the compiled-method dispatch.
pub(super) fn emit(
    emitter: &mut Emitter,
    data: &mut DataSection,
    groups: &[ThrowableDispatchGroup],
) {
    for (index, group) in groups.iter().enumerate() {
        let names_label = format!("__elephc_eval_throwable_names_{}", index);
        let next_label = format!("__elephc_eval_throwable_next_{}", index);
        // -- enter this group's name comparisons only for its classes --
        emit_class_id_branches(emitter, &group.class_ids, &names_label);
        abi::emit_jump(emitter, &next_label);
        emitter.label(&names_label);
        // -- select the accessor body; an unmatched name falls through --
        for (method, body_label) in &group.accessors {
            emit_name_branch(emitter, data, method, body_label);
        }
        emitter.label(&next_label);
    }
}

/// Branches to `target_label` when the receiver's class id is one of `class_ids`.
fn emit_class_id_branches(emitter: &mut Emitter, class_ids: &[u64], target_label: &str) {
    // -- load the receiver class id once for every comparison --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [sp, #16]");                           // reload the unboxed object pointer before the Throwable class tests
            emitter.instruction("ldr x9, [x9]");                                // load the receiver class id for Throwable dispatch
        }
        Arch::X86_64 => {
            emitter.instruction("mov r11, QWORD PTR [rbp - 24]");               // reload the unboxed object pointer before the Throwable class tests
            emitter.instruction("mov r11, QWORD PTR [r11]");                    // load the receiver class id for Throwable dispatch
        }
    }
    // -- branch as soon as one class id matches --
    for class_id in class_ids {
        match emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_load_int_immediate(emitter, "x10", *class_id as i64);
                emitter.instruction("cmp x9, x10");                             // compare the receiver class id against this Throwable class
                emitter.instruction(&format!("b.eq {}", target_label));         // compare accessor names once the class matches
            }
            Arch::X86_64 => {
                abi::emit_load_int_immediate(emitter, "r10", *class_id as i64);
                emitter.instruction("cmp r11, r10");                            // compare the receiver class id against this Throwable class
                emitter.instruction(&format!("je {}", target_label));           // compare accessor names once the class matches
            }
        }
    }
}

/// Branches to `body_label` when the requested method name matches `method_key`.
fn emit_name_branch(
    emitter: &mut Emitter,
    data: &mut DataSection,
    method_key: &str,
    body_label: &str,
) {
    let (label, len) = data.add_string(method_key.as_bytes());
    // -- compare the requested name with this accessor, ignoring case --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x1, [sp, #0]");                            // reload requested method-name pointer
            emitter.instruction("ldr x2, [sp, #8]");                            // reload requested method-name length
            abi::emit_symbol_address(emitter, "x3", &label);
            abi::emit_load_int_immediate(emitter, "x4", len as i64);
            emitter.instruction("bl __rt_strcasecmp");                          // compare Throwable method names with PHP case-insensitive rules
            abi::emit_branch_if_zero_wide(emitter, "x0", body_label);           // dispatch to the shared accessor body when names match
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // reload requested method-name pointer
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // reload requested method-name length
            abi::emit_symbol_address(emitter, "rdx", &label);
            abi::emit_load_int_immediate(emitter, "rcx", len as i64);
            emitter.instruction("call __rt_strcasecmp");                        // compare Throwable method names with PHP case-insensitive rules
            emitter.instruction("test rax, rax");                               // check whether the method names matched
            emitter.instruction(&format!("je {}", body_label));                 // dispatch to the shared accessor body when names match
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Builds a module holding the classes of `source` and the builtin throwables.
    fn module_with_classes(target: Target, source: &str) -> Module {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let mut module = Module::new(target);
        module.class_infos = crate::types::check(&program).unwrap().classes;
        module
    }

    /// Returns the accessor names the bridge answers for one class.
    fn accessors_of(module: &Module, groups: &[ThrowableDispatchGroup], class: &str) -> Vec<&'static str> {
        let id = module.class_infos[class].class_id;
        groups
            .iter()
            .filter(|group| group.class_ids.contains(&id))
            .flat_map(|group| group.accessors.iter().map(|(method, _)| *method))
            .collect()
    }

    /// Program classes inherit every final accessor, while an accessor implemented by another
    /// class and unrelated classes stay with the compiled-method dispatch.
    #[test]
    fn throwable_groups_follow_the_implementing_class() {
        let mut module = module_with_classes(
            Target::parse("linux-x86_64").unwrap(),
            "<?php class PlainEx extends Exception {} class PropEx extends TypeError { public int $n = 1; } class StrEx extends PlainEx { public function __toString(): string { return 'x'; } } class CodeEx extends PlainEx {} class Other { public function getMessage(): string { return ''; } }",
        );
        // The PDO prelude reimplements the final getCode() this way.
        module.class_infos.get_mut("CodeEx").unwrap().method_impl_classes
            .insert("getcode".to_string(), "PDOException".to_string());
        let groups = collect_groups(&module);
        for class in ["Exception", "PlainEx", "PropEx"] {
            let accessors = accessors_of(&module, &groups, class);
            for method in ["getmessage", "getcode", "getline", "getfile", "gettrace",
                "gettraceasstring", "getprevious", "__tostring"] {
                assert!(accessors.contains(&method), "{class}::{method}");
            }
        }
        let overridden = accessors_of(&module, &groups, "StrEx");
        assert!(overridden.contains(&"getmessage") && !overridden.contains(&"__tostring"));
        let recoded = accessors_of(&module, &groups, "CodeEx");
        assert!(recoded.contains(&"getmessage") && !recoded.contains(&"getcode"));
        assert!(accessors_of(&module, &groups, "Other").is_empty());
    }

    /// Every supported target tests each program class id and reaches each accessor body.
    #[test]
    fn throwable_dispatch_reaches_every_body_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = module_with_classes(target, "<?php class PlainEx extends Exception {}");
            let mut emitter = Emitter::new(target);
            emit(&mut emitter, &mut DataSection::new(), &collect_groups(&module));
            let asm = emitter.output();
            let id = module.class_infos["PlainEx"].class_id;
            let id_test = if target.arch == Arch::AArch64 {
                format!("mov x10, #{id}\n")
            } else {
                format!("mov r10, {id}\n")
            };
            assert!(asm.contains(&id_test), "{name}: {asm}");
            for (method, body_label) in accessor_bodies() {
                assert!(asm.contains(body_label), "{name}: {method}");
            }
        }
    }
}

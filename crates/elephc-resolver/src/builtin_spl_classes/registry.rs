//! Purpose:
//! Owns the public builtin class-name registry used while injecting checker metadata.
//! Performs redeclaration checks before synthetic classes are added.
//!
//! Called from:
//! - `super::inject_builtin_spl_classes()`.
//!
//! Key details:
//! - The lists mirror public builtin classes, not private compiler helper classes.
//! - Name comparison uses PHP's case-insensitive symbol keying.

use std::collections::HashMap;

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::names::php_symbol_key;
use crate::types_traits::FlattenedClass;

use elephc_core::class_schema::InterfaceDeclInfo;

pub const SPL_CLASS_NAMES: &[&str] = &[
    "SplDoublyLinkedList",
    "SplStack",
    "SplQueue",
    "SplFixedArray",
    "EmptyIterator",
    "InternalIterator",
    "ArrayIterator",
    "RecursiveArrayIterator",
    "ArrayObject",
    "IteratorIterator",
    "LimitIterator",
    "NoRewindIterator",
    "InfiniteIterator",
    "FilterIterator",
    "CallbackFilterIterator",
    "CachingIterator",
    "RecursiveFilterIterator",
    "RecursiveCallbackFilterIterator",
    "RecursiveIteratorIterator",
    "ParentIterator",
    "RegexIterator",
    "RecursiveRegexIterator",
    "SplFileInfo",
    "SplFileObject",
    "SplTempFileObject",
    "DirectoryIterator",
    "FilesystemIterator",
    "GlobIterator",
    "RecursiveDirectoryIterator",
    "RecursiveCachingIterator",
    "AppendIterator",
    "MultipleIterator",
    "SplHeap",
    "SplMaxHeap",
    "SplMinHeap",
    "SplPriorityQueue",
    "SplObjectStorage",
];

const PHAR_CLASS_NAMES: &[&str] = &["Phar", "PharData", "PharFileInfo"];

/// Returns whether `program` can reach any of the builtin SPL or Phar classes.
///
/// WHY THIS GATE EXISTS, measured rather than assumed. Registering these 40 classes costs
/// **27 ms of the type-check phase** — 54% of it for `<?php echo 1;`, and about 12% of that
/// program's whole compile. It is not the registration that costs (7 ms builds all 99 builtin
/// classes); it is the checker afterwards walking every one of them to patch signatures,
/// validate contracts and flatten inheritance. A program that names none of them pays for all
/// of them.
///
/// THE FAILURE MODE IS LOUD, which is what makes this gate acceptable. Under-detect, and the
/// checker reports `Unknown type: ArrayObject` at the reference site — a compile error the user
/// can read, not a miscompile. That is the opposite of the prelude-pruning hazard, where a
/// dropped `function_exists` subject silently flips a guard.
///
/// The reference can be a TYPE (`new ArrayObject`, `extends SplStack`, a hint, `instanceof`,
/// `Spl…::`) or a STRING (`class_exists('ArrayObject')`, `new $c` after `$c = 'SplStack'`), so
/// both are consulted. Enumerating the symbol table — `get_declared_classes()`, `eval` — names
/// nothing at all, and registers everything.
///
/// IT SEES THE PROGRAM AFTER PRELUDE INJECTION, which is what makes it safe for a prelude to name
/// one of these classes: the checker runs downstream of every `inject_*` pass, so a surface that
/// hints `ArrayObject` registers it just as user code would.
///
/// IT ALSO SEES UNRESOLVED NAMES. `namespace App; new ArrayObject;` resolves to `App\ArrayObject`
/// later, but this predicate matches on the written name and registers the builtin surface
/// anyway. That over-registers, which costs time and breaks nothing.
///
/// The set is `SPL_CLASS_NAMES` plus `PHAR_CLASS_NAMES`; they are not split because
/// `PharFileInfo extends SplFileInfo`, so gating Phar separately would imply the SPL gate anyway.
pub fn program_may_reference_spl(program: &[elephc_chopper::syntax::parser::ast::Stmt]) -> bool {
    let usage = elephc_preludes::prelude_prune::usage::collect(program);
    if usage.introspects {
        return true;
    }
    // `unserialize` names its class inside the DATA, where no static walk can read it, exactly as
    // the date/time gate treats it. Without this a valid serialized `SplFixedArray` came back as
    // `__PHP_Incomplete_Class`, and adding an unrelated `class_exists("SplFixedArray")` to the
    // program "fixed" it — the signature of a gate that closed on a reference it could not see.
    if usage.references("unserialize") {
        return true;
    }
    // `new $c` names its class in a VALUE, so there is no reference site for the walk below to
    // find and no `Unknown type` for the checker to report: the program compiles and dies at
    // runtime with `Class "ArrayObject" not found`, where php constructs the object. Eleven of
    // these classes are in `dynamic_new::supported_dynamic_new_builtin_class_names`, so the
    // dispatch can reach them and the gate has to widen exactly as the throwable one does.
    if usage.constructs_dynamic_class {
        return true;
    }
    SPL_CLASS_NAMES
        .iter()
        .chain(PHAR_CLASS_NAMES.iter())
        .any(|name| {
            let key = php_symbol_key(name);
            usage.classes.contains(&key) || usage.literals.contains(&key)
        })
}

/// Rejects a user declaration that would shadow one of these builtin classes.
///
/// THIS MUST RUN WHETHER OR NOT THE CLASSES ARE REGISTERED. It is a statement about the USER's
/// declarations, not about ours. Gating it alongside the registration — which the first cut of
/// the pay-for-use change did — let `class SplFileInfo {}` through in silence, because declaring
/// a name is not REFERENCING it: the predicate said "no SPL here", nothing was registered, and
/// nothing was there to collide with. `error_tests::spl_builtins` failed thirteen ways and said
/// so.
pub fn ensure_no_redeclarations(
    interface_map: &HashMap<String, InterfaceDeclInfo>,
    class_map: &HashMap<String, FlattenedClass>,
) -> Result<(), CompileError> {
    ensure_no_class_redeclarations(
        interface_map,
        class_map,
        SPL_CLASS_NAMES,
        "Cannot redeclare built-in SPL class",
    )?;
    ensure_no_class_redeclarations(
        interface_map,
        class_map,
        PHAR_CLASS_NAMES,
        "Cannot redeclare built-in class",
    )
}

/// Checks one public builtin-class family for user/interface redeclarations.
fn ensure_no_class_redeclarations(
    interface_map: &HashMap<String, InterfaceDeclInfo>,
    class_map: &HashMap<String, FlattenedClass>,
    class_names: &[&str],
    message_prefix: &str,
) -> Result<(), CompileError> {
    for class_name in class_names {
        let class_key = php_symbol_key(class_name);
        if interface_map
            .keys()
            .any(|name| php_symbol_key(name) == class_key)
            || class_map
                .keys()
                .any(|name| php_symbol_key(name) == class_key)
        {
            return Err(CompileError::new(
                elephc_chopper::syntax::span::Span::dummy(),
                &format!("{}: {}", message_prefix, class_name),
            ));
        }
    }

    Ok(())
}



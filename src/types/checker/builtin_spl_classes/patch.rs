//! Purpose:
//! Applies post-injection checker signature refinements for SPL iterator storage metadata.
//! Keeps concrete PhpType patches separate from class-shape construction.
//!
//! Called from:
//! - `super::patch_builtin_spl_storage_signatures()`.
//!
//! Key details:
//! - Some synthetic class properties need precise runtime PhpType metadata after flattening.
//! - Object and callable storage types are tightened here without changing source-level declarations.

use crate::names::php_symbol_key;
use crate::types::builtin_classes::spl_native_storage_ancestor;
use crate::types::PhpType;

use super::common::{
    null_expr, SPL_ITER_INDEX_PROPERTY, SPL_ITER_MODE_PROPERTY, SPL_STORAGE_PROPERTY,
};
use super::super::Checker;

/// Gives the hidden native slots of the runtime-backed containers their physical types.
///
/// A user subclass carries its own copy of the inherited slots, so every descendant is visited.
/// The slots lead the property list; a user property that reuses one of their names comes later
/// and keeps its declared type.
fn patch_native_storage_types(checker: &mut Checker) {
    let containers: Vec<(String, usize)> = checker
        .classes
        .keys()
        .filter_map(|name| {
            let slots = match spl_native_storage_ancestor(name, &checker.classes)? {
                "SplFixedArray" => 1,
                _ => 3,
            };
            Some((name.clone(), slots))
        })
        .collect();
    for (class_name, slots) in containers {
        let Some(class_info) = checker.classes.get_mut(&class_name) else { continue };
        for (name, ty) in class_info.properties.iter_mut().take(slots) {
            if name == SPL_STORAGE_PROPERTY {
                *ty = PhpType::Array(Box::new(PhpType::Mixed));
            } else if name == SPL_ITER_INDEX_PROPERTY || name == SPL_ITER_MODE_PROPERTY {
                *ty = PhpType::Int;
            }
        }
    }
}

/// Patches builtin SPL storage signatures in the compiler metadata registry.
pub(super) fn patch_builtin_spl_storage_signatures(checker: &mut Checker) {
    patch_native_storage_types(checker);
    // `json_encode()` calls the method through `JsonSerializable`, whose result is a boxed `mixed`.
    // A subclass holds its own copy of the signature, which must describe the body it inherits.
    let json_key = php_symbol_key("jsonSerialize");
    for class_info in checker.classes.values_mut() {
        if class_info.method_impl_classes.get(&json_key).is_some_and(|class| class == "SplFixedArray") {
            if let Some(sig) = class_info.methods.get_mut(&json_key) {
                sig.return_type = PhpType::Mixed;
            }
        }
    }
    let return_type = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let method_key = php_symbol_key("getArrayCopy");
    for class_name in ["ArrayIterator", "ArrayObject"] {
        if let Some(class_info) = checker.classes.get_mut(class_name) {
            if let Some(sig) = class_info.methods.get_mut(&method_key) {
                sig.return_type = return_type.clone();
            }
        }
    }
    // These synthetic snapshot bodies return named entries, including inherited variants.
    // `SplObjectStorage::__serialize()` is not among them: it returns PHP's positional
    // `[[object, info, ...], members]` wire shape, which keeps its declared `array` type.
    for class_name in ["SplDoublyLinkedList", "SplQueue", "SplStack", "SplHeap",
        "SplMinHeap", "SplMaxHeap", "SplPriorityQueue", "SplObjectStorage", "MultipleIterator"]
    {
        if let Some(class_info) = checker.classes.get_mut(class_name) {
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("__debugInfo")) {
                sig.return_type = PhpType::AssocArray {
                    key: Box::new(PhpType::Str),
                    value: Box::new(PhpType::Mixed),
                };
            }
        }
    }
    if let Some(class_info) = checker.classes.get_mut("IteratorIterator") {
        if let Some(sig) = class_info.methods.get_mut("__construct") {
            if let Some((_, ty)) = sig.params.first_mut() {
                *ty = PhpType::Object("Traversable".to_string());
            }
            if sig.params.len() == 1 {
                sig.params.push((
                    "class".to_string(),
                    PhpType::Union(vec![PhpType::Str, PhpType::Void]),
                ));
                sig.param_type_exprs.push(None);
                sig.defaults.push(Some(null_expr()));
                sig.ref_params.push(false);
                sig.declared_params.push(true);
            }
        }
    }
    if let Some(class_info) = checker.classes.get_mut("AppendIterator") {
        for (name, ty) in &mut class_info.properties {
            if name == "iterators" {
                *ty = PhpType::Array(Box::new(PhpType::Object("Iterator".to_string())));
            } else if name == "iteratorKeys" {
                *ty = PhpType::Array(Box::new(PhpType::Mixed));
            } else if name == "iteratorActive" {
                *ty = PhpType::Array(Box::new(PhpType::Bool));
            } else if name == "arrayIterator" {
                *ty = PhpType::Object("__ElephcAppendIteratorArrayIterator".to_string());
            }
        }
    }
    let iterator_array_type = PhpType::Array(Box::new(PhpType::Object("Iterator".to_string())));
    if let Some(class_info) = checker.classes.get_mut("MultipleIterator") {
        for (name, ty) in &mut class_info.properties {
            if name == "iterators" {
                *ty = iterator_array_type.clone();
            } else if name == "infos" {
                *ty = PhpType::Array(Box::new(PhpType::Mixed));
            }
        }
        for method in ["key", "current"] {
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method)) {
                sig.return_type = PhpType::Mixed;
            }
        }
    }
    if let Some(class_info) = checker.classes.get_mut("CallbackFilterIterator") {
        for (name, ty) in &mut class_info.properties {
            if name == "callback" {
                *ty = PhpType::Callable;
            } else if name == "callbackEnv" {
                *ty = PhpType::Pointer(None);
            }
        }
    }
    for class_name in [
        "RecursiveFilterIterator",
        "RecursiveCallbackFilterIterator",
        "ParentIterator",
    ] {
        if let Some(class_info) = checker.classes.get_mut(class_name) {
            for (name, ty) in &mut class_info.properties {
                if name == "callback" {
                    *ty = PhpType::Callable;
                } else if name == "callbackEnv" {
                    *ty = PhpType::Pointer(None);
                }
            }
        }
    }
    if let Some(class_info) = checker.classes.get_mut("RecursiveIteratorIterator") {
        for (name, ty) in &mut class_info.properties {
            match name.as_str() {
                "root" => *ty = PhpType::Object("RecursiveIterator".to_string()),
                "states" | "depths" => {
                    *ty = PhpType::Array(Box::new(PhpType::Int));
                }
                "iterators" => {
                    *ty = PhpType::Array(Box::new(PhpType::Object(
                        "RecursiveIterator".to_string(),
                    )));
                }
                _ => {}
            }
        }
    }
    for class_name in ["CachingIterator", "RecursiveCachingIterator"] {
        if let Some(class_info) = checker.classes.get_mut(class_name) {
            for (name, ty) in &mut class_info.properties {
                if name == "cache" {
                    *ty = PhpType::AssocArray {
                        key: Box::new(PhpType::Mixed),
                        value: Box::new(PhpType::Mixed),
                    };
                } else if name == "currentKey" || name == "currentValue" {
                    *ty = PhpType::Mixed;
                }
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getCache")) {
                sig.return_type = PhpType::AssocArray {
                    key: Box::new(PhpType::Mixed),
                    value: Box::new(PhpType::Mixed),
                };
            }
        }
    }
}

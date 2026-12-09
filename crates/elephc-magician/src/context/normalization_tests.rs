//! Purpose:
//! Checks the declared-name registration complexity and duplicate rules.
//!
//! Called from:
//! - The Magician unit test harness.
//!
//! Key details:
//! - A probe counter, not a timer, proves registering N names does O(N) duplicate checks.

use super::*;

/// Registering N compiled names costs one duplicate probe per name, not a walk over the
/// names before it: the startup registration of a framework's class inventory was O(N^2).
#[test]
fn external_declared_name_registration_is_linear() {
    const N: usize = 200_000;
    let mut context = ElephcEvalContext::new();
    for i in 0..N {
        assert!(context.define_external_declared_class_name(&format!("App\\Ns{}\\Class{i}", i % 97)));
    }
    assert_eq!(context.own_declared_class_names.len(), N);
    assert_eq!(context.own_declared_class_names.probes.load(std::sync::atomic::Ordering::Relaxed), N);
    assert_eq!(context.declared_class_names().len(), N);
}

/// The hash index keeps the old duplicate rules: case-insensitive, leading backslash
/// ignored, first spelling and declaration order preserved, empty names refused.
#[test]
fn external_declared_name_keeps_first_spelling_and_order() {
    let mut context = ElephcEvalContext::new();
    assert!(context.define_external_declared_class_name("\\Foo\\Bar"));
    assert!(context.define_external_declared_class_name("foo\\BAR"));
    assert!(context.define_external_declared_class_name("Baz"));
    assert!(!context.define_external_declared_class_name("\\"));
    assert!(context.define_external_declared_interface_name("Foo\\Bar"));
    assert_eq!(context.declared_class_names(), vec!["Foo\\Bar".to_string(), "Baz".to_string()]);
    assert_eq!(context.declared_interface_names(), vec!["Foo\\Bar".to_string()]);
    context.own_declared_class_names.clear();
    assert!(context.define_external_declared_class_name("foo\\bar"));
    assert_eq!(context.declared_class_names(), vec!["foo\\bar".to_string()]);
}

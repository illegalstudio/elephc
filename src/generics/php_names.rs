//! Purpose:
//! Gives every instantiation of a PHPDoc class template the name php-src reports for it.
//!
//! Called from:
//! - `crate::generics::monomorphize()`, once the instantiation fixpoint has settled.
//!
//! Key details:
//! - php-src ignores doc comments, so `/** @template T */ class Box` declares one class named
//!   `Box`. Monomorphization still compiles one class per instantiation (`Box<int>`,
//!   `Box<mixed>`); each one records `Box` as `ClassInfo::php_name`, which runtime class names
//!   and `::class` report, while storage and dispatch stay per instantiation (issue #2681).
//! - A native template (`class Box<T>`) is compiler syntax, and its instantiations keep their
//!   instantiated names.
//! - A lifted constructor template is a template whose declared name may itself be an
//!   instantiation (`Pair<int>` for `Pair<int><string>`), so the name is resolved through it.
//! - Runtime lookups of `Box` by name resolve to one owner: the instantiation a bare `Box`
//!   mention reads as, or else the only instantiation. With several instantiations and no bare
//!   one, `Box` stays unresolved by name.

use std::collections::HashMap;

use super::classes::{template_key, Template, Templates};
use crate::parser::ast::StmtKind;
use crate::types::ClassInfo;

/// Records the PHP-visible name of every class in `classes` that instantiates a PHPDoc class
/// template, and marks the class that answers runtime lookups of each such name.
pub(super) fn apply<S: std::hash::BuildHasher>(
    classes: &mut HashMap<String, ClassInfo, S>,
    templates: &Templates,
) {
    if !templates.declarations().any(is_docblock_class_template) {
        return;
    }
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    let mut names: Vec<String> = classes.keys().cloned().collect();
    names.sort();
    for name in names {
        let Some(visible) = php_visible_name(&name, templates) else {
            continue;
        };
        if let Some(info) = classes.get_mut(&name) {
            info.php_name = Some(visible.clone());
        }
        members.entry(visible).or_default().push(name);
    }
    for (visible, instantiations) in members {
        let bare = bare_instantiation(&visible, templates);
        let owner = match bare.filter(|bare| instantiations.contains(bare)) {
            Some(bare) => Some(bare),
            None if instantiations.len() == 1 => instantiations.first().cloned(),
            None => None,
        };
        if let Some(info) = owner.and_then(|owner| classes.get_mut(&owner)) {
            info.owns_php_name = true;
        }
    }
}

/// Returns whether `template` is a class whose type parameters all come from PHPDoc.
fn is_docblock_class_template(template: &Template) -> bool {
    matches!(template.declaration.kind, StmtKind::ClassDecl { .. }) && template.is_docblock_only()
}

/// Returns the template `name` directly instantiates: the longest declared name followed by `<`.
fn instantiated_template<'t>(name: &str, templates: &'t Templates) -> Option<&'t Template> {
    templates
        .declarations()
        .filter(|template| {
            name.strip_prefix(template.declared_name.as_str())
                .is_some_and(|rest| rest.starts_with('<'))
        })
        .max_by_key(|template| template.declared_name.len())
}

/// Returns the name PHP code observes for the class compiled as `name`, or `None` when it is the
/// compiled name itself.
fn php_visible_name(name: &str, templates: &Templates) -> Option<String> {
    let template = instantiated_template(name, templates)?;
    if !is_docblock_class_template(template) {
        return None;
    }
    Some(
        php_visible_name(&template.declared_name, templates)
            .unwrap_or_else(|| template.declared_name.clone()),
    )
}

/// Returns the class a bare mention of the template declared as `visible` reads as, following
/// lifted constructor templates until the name is no longer a template.
fn bare_instantiation(visible: &str, templates: &Templates) -> Option<String> {
    let mut template = templates.by_key(&template_key(visible))?;
    // Each step appends one argument list, and a lifted template exists only for a finite set
    // of names, so the walk is bounded by the template count.
    for _ in 0..=templates.declarations().count() {
        let bindings: super::Bindings = template
            .type_params
            .iter()
            .map(|param| param.name.clone())
            .zip(template.bare_arguments())
            .collect();
        let name = super::instantiated_name(&template.declared_name, &bindings);
        match templates.by_key(&template_key(&name)) {
            Some(next) => template = next,
            None => return Some(name),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    /// Monomorphizes `source` and returns `(compiled name, php_name, owns_php_name)` for every
    /// class whose name carries type arguments, sorted by compiled name.
    fn instantiated_classes(source: &str) -> Vec<(String, Option<String>, bool)> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let program = crate::parser::parse(&tokens).expect("parse failed");
        let program = crate::docblock::apply(program, source);
        let program = crate::name_resolver::resolve(program).expect("name resolution failed");
        let (_, result) = crate::generics::monomorphize(program, |program, context| {
            crate::types::check_with_options_and_bounds(program, Default::default(), context)
        })
        .unwrap_or_else(|error| panic!("{}", error.message));
        let mut classes: Vec<_> = result
            .classes
            .iter()
            .filter(|(name, _)| name.contains('<'))
            .map(|(name, info)| (name.clone(), info.php_name.clone(), info.owns_php_name))
            .collect();
        classes.sort();
        classes
    }

    /// Every instantiation of a PHPDoc class template reports the template's written name, and
    /// the bare reading answers name lookups.
    #[test]
    fn docblock_class_instantiations_report_the_template_name() {
        let classes = instantiated_classes(
            "<?php /** @template T */ class Box { /** @param T $v */ \
             public function __construct(public $v) {} } \
             function take(Box $b): int { return 1; } \
             new Box(5); new Box('x');",
        );
        let box_name = Some("Box".to_string());
        assert_eq!(
            classes,
            vec![
                ("Box<int>".to_string(), box_name.clone(), false),
                ("Box<mixed>".to_string(), box_name.clone(), true),
                ("Box<string>".to_string(), box_name, false),
            ]
        );
    }

    /// A sole instantiation answers name lookups when the bare reading was never built.
    #[test]
    fn sole_docblock_instantiation_owns_the_template_name() {
        let classes = instantiated_classes(
            "<?php /** @template T */ class Box { /** @param T $v */ \
             public function __construct(public $v) {} } new Box(5);",
        );
        assert_eq!(classes, vec![("Box<int>".to_string(), Some("Box".to_string()), true)]);
    }

    /// Native generic classes keep their instantiated names.
    #[test]
    fn native_class_instantiations_keep_their_names() {
        let classes = instantiated_classes(
            "<?php class Box<T> { public function __construct(public T $v) {} } new Box<int>(5);",
        );
        assert_eq!(classes, vec![("Box<int>".to_string(), None, false)]);
    }

    /// A PHPDoc constructor template names the class it lifts onto, through every level.
    #[test]
    fn constructor_templates_report_the_class_name() {
        let classes = instantiated_classes(
            "<?php class Value {\n/**\n * @template T\n * @param T $v\n */\n\
             public function __construct(public $v) {} } new Value(7);",
        );
        assert_eq!(classes, vec![("Value<int>".to_string(), Some("Value".to_string()), true)]);
    }
}

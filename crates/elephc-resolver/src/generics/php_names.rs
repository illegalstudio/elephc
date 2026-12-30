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
use elephc_chopper::syntax::parser::ast::StmtKind;
use super::GenericCheckResult;

/// Records the PHP-visible name of every class in `classes` that instantiates a PHPDoc class
/// template, and marks the class that answers runtime lookups of each such name.
pub(super) fn apply<R: GenericCheckResult + ?Sized>(result: &mut R, templates: &Templates) {
    if !templates.declarations().any(is_docblock_class_template) {
        return;
    }
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    let mut names = result.class_names();
    names.sort();
    for name in names {
        let Some(visible) = php_visible_name(&name, templates) else {
            continue;
        };
        if let Some(info) = result.class_info_mut(&name) {
            *info.php_name_mut() = Some(visible.clone());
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
        if let Some(owner) = owner {
            if let Some(info) = result.class_info_mut(&owner) {
                *info.owns_php_name_mut() = true;
            }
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

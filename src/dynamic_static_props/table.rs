//! Purpose:
//! The class table `dynamic_static_props` resolves a run-time class name against: which classes
//! declare a static property, with what visibility, and how they inherit.
//!
//! Called from:
//! - `crate::dynamic_static_props::rewrite()`.
//!
//! Key details:
//! - Built from the program's own class and trait declarations, after the autoload pass, so it is
//!   the closed world the checker will see.
//! - A static property comes from the class itself or from a trait it uses (each user gets its
//!   own copy); a subclass without a redeclaration shares its ancestor's slot, which
//!   `resolutions` reports as the owner.

use crate::fast_hash::FastMap as HashMap;
use crate::parser::ast::{Stmt, StmtKind, TypeExpr, Visibility};

/// One declared class or trait.
struct Entry {
    name: String,
    parent: Option<String>,
    traits: Vec<String>,
    statics: Vec<(String, Visibility, Option<TypeExpr>)>,
    is_trait: bool,
}

/// Every class and trait of the program, keyed by lowercased name.
pub(super) struct ClassTable {
    entries: HashMap<String, Entry>,
    order: Vec<String>,
}

/// One class that can name a static property: `class` reaches the slot `owner` declares.
pub(super) struct Resolution {
    pub class: String,
    pub owner: String,
    pub visibility: Visibility,
    /// The declared type of the slot, `None` when the property is untyped.
    pub declared_type: Option<TypeExpr>,
}

/// Lowercases a class name and drops a leading separator.
fn key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

impl ClassTable {
    /// Collects the class and trait declarations of `program`, at any depth.
    pub(super) fn collect(program: &[Stmt]) -> Self {
        let mut table = ClassTable { entries: HashMap::default(), order: Vec::new() };
        crate::parser::ast::visit::walk_stmts(program, &mut |stmt| {
            let (name, parent, trait_uses, properties, is_trait) = match &stmt.kind {
                StmtKind::ClassDecl { name, extends, trait_uses, properties, .. } => {
                    (name, extends.as_ref(), trait_uses, properties, false)
                }
                StmtKind::TraitDecl { name, trait_uses, properties, .. } => {
                    (name, None, trait_uses, properties, true)
                }
                _ => return,
            };
            let entry = Entry {
                name: name.clone(),
                parent: parent.map(|parent| parent.as_str().to_string()),
                traits: trait_uses
                    .iter()
                    .flat_map(|used| used.trait_names.iter().map(|n| n.as_str().to_string()))
                    .collect(),
                statics: properties
                    .iter()
                    .filter(|property| property.is_static)
                    .map(|property| (property.name.clone(), property.visibility.clone(), property.type_expr.clone()))
                    .collect(),
                is_trait,
            };
            let entry_key = key(name);
            if !table.entries.contains_key(&entry_key) {
                table.order.push(entry_key.clone());
                table.entries.insert(entry_key, entry);
            }
        });
        table
    }

    /// Returns the visibility and declared type of static `property` as `class` itself declares it, own or via traits.
    fn declared_slot(&self, class: &str, property: &str, depth: usize) -> Option<(Visibility, Option<TypeExpr>)> {
        let entry = self.entries.get(&key(class))?;
        if let Some((_, visibility, declared)) = entry.statics.iter().find(|(name, _, _)| name == property) {
            return Some((visibility.clone(), declared.clone()));
        }
        if depth > 32 {
            return None;
        }
        entry
            .traits
            .iter()
            .find_map(|used| self.declared_slot(used, property, depth + 1))
    }

    /// Returns whether `class` is `ancestor` or inherits from it.
    pub(super) fn is_subclass_of(&self, class: &str, ancestor: &str) -> bool {
        let target = key(ancestor);
        let mut current = Some(class.to_string());
        let mut guard = 0;
        while let Some(name) = current {
            if key(&name) == target {
                return true;
            }
            guard += 1;
            if guard > 64 {
                return false;
            }
            current = self.entries.get(&key(&name)).and_then(|e| e.parent.clone());
        }
        false
    }

    /// Returns, for every class that can name static `property`, the class whose slot it
    /// resolves to and that slot's visibility: the class itself or the nearest ancestor that
    /// declares it. A class with no such ancestor is absent.
    pub(super) fn resolutions(&self, property: &str) -> Vec<Resolution> {
        let mut found = Vec::new();
        for entry_key in &self.order {
            let entry = &self.entries[entry_key];
            if entry.is_trait {
                continue;
            }
            let mut current = Some(entry.name.clone());
            let mut guard = 0;
            while let Some(name) = current {
                if let Some((visibility, declared_type)) = self.declared_slot(&name, property, 0) {
                    found.push(Resolution {
                        class: entry.name.clone(),
                        owner: name,
                        visibility,
                        declared_type,
                    });
                    break;
                }
                guard += 1;
                if guard > 64 {
                    break;
                }
                current = self.entries.get(&key(&name)).and_then(|e| e.parent.clone());
            }
        }
        found
    }

    /// Returns whether `name` declares a trait.
    pub(super) fn is_trait(&self, name: &str) -> bool {
        self.entries.get(&key(name)).is_some_and(|entry| entry.is_trait)
    }
}

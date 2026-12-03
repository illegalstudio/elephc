//! Purpose:
//! Keeps one return contract for every body a virtual method call can reach.
//! A call through a parent type reads the parent's signature, but at run time it can enter any
//! overriding body, so each body's inferred return type has to agree with that signature.
//!
//! Called from:
//! - `crate::types::checker::method_pass` after a method body's return type is inferred.
//!
//! Key details:
//! - A dispatch group is the set of classes whose method `m` descends from the same topmost
//!   non-private declaration, with the distinct bodies those classes run.
//! - When every undeclared body infers the same type the group keeps it, so agreeing hierarchies
//!   stay typed; a disagreement degrades the whole group to `mixed`, the representation every
//!   body can return and every caller can read.
//! - A body that cannot return (it always throws or exits) and an abstract declaration take no
//!   part in the agreement, and a body with a declared return type keeps its declaration.
//! - A declared type is also a representation: when the declarations and bodies of a group return
//!   in different representations (`int` beside `int|string`, `?int` beside `int`, `?A` beside
//!   `A`), every declared signature that is not already a boxed cell returns the boxed `mixed`
//!   cell, whose representation a caller through any of them can read. Two classes, or two
//!   declarations of one representation, agree and keep their declared types.

use std::collections::HashMap;

use crate::parser::ast::Visibility;
use crate::types::{merge_array_key_types, ClassInfo, FunctionSig, PhpType};

use super::Checker;

/// The classes sharing one overridable method and the distinct bodies they run.
pub(crate) struct DispatchGroup {
    /// Every class whose method table dispatches the method through this group.
    members: Vec<String>,
    /// The classes declaring the bodies (or abstract declarations) the group can reach.
    impls: Vec<String>,
}

/// Every dispatch group of the registered classes, plus the class count it was built for.
pub(crate) struct DispatchIndex {
    /// `classes.len()` when the index was built: class tables only change while classes register.
    class_count: usize,
    /// The group of each `(class, method key, is_static)`.
    by_member: HashMap<(String, String, bool), usize>,
    /// The groups with at least two distinct bodies; a lone body needs no agreement.
    groups: Vec<DispatchGroup>,
}

/// Returns the signature table and the implementation map that serve `is_static` methods.
fn method_tables(
    info: &ClassInfo,
    is_static: bool,
) -> (&HashMap<String, FunctionSig>, &HashMap<String, String>) {
    if is_static {
        (&info.static_methods, &info.static_method_impl_classes)
    } else {
        (&info.methods, &info.method_impl_classes)
    }
}

/// Returns whether `key` is private on `info`: a private method is never dispatched virtually.
fn method_is_private(info: &ClassInfo, key: &str, is_static: bool) -> bool {
    let visibilities = if is_static {
        &info.static_method_visibilities
    } else {
        &info.method_visibilities
    };
    visibilities.get(key) == Some(&Visibility::Private)
}

/// Finds the topmost ancestor of `name` that still carries the non-private method `key`.
fn dispatch_root(
    classes: &HashMap<String, ClassInfo>,
    name: &str,
    key: &str,
    is_static: bool,
) -> String {
    let mut current = name;
    for _ in 0..256 {
        let Some(parent) = classes.get(current).and_then(|info| info.parent.as_deref()) else {
            break;
        };
        let Some(parent_info) = classes.get(parent) else {
            break;
        };
        if !method_tables(parent_info, is_static).0.contains_key(key)
            || method_is_private(parent_info, key, is_static)
        {
            break;
        }
        current = parent;
    }
    current.to_string()
}

impl DispatchIndex {
    /// Groups the methods of every registered class by the declaration they descend from.
    fn build(classes: &HashMap<String, ClassInfo>) -> Self {
        let mut by_root: HashMap<(String, String, bool), (Vec<String>, Vec<String>)> =
            HashMap::new();
        for (name, info) in classes {
            for is_static in [false, true] {
                let (methods, impls) = method_tables(info, is_static);
                for key in methods.keys() {
                    if method_is_private(info, key, is_static) {
                        continue;
                    }
                    // An abstract declaration has no body, so its class stands for it: the
                    // declaration is a member of the group whose signature callers read.
                    let impl_class = impls.get(key).unwrap_or(name);
                    let root = dispatch_root(classes, name, key, is_static);
                    let entry = by_root.entry((root, key.clone(), is_static)).or_default();
                    entry.0.push(name.clone());
                    if !entry.1.contains(impl_class) {
                        entry.1.push(impl_class.clone());
                    }
                }
            }
        }
        let mut by_member = HashMap::new();
        let mut groups = Vec::new();
        for ((_, key, is_static), (members, impls)) in by_root {
            if impls.len() < 2 {
                continue;
            }
            let id = groups.len();
            for member in &members {
                by_member.insert((member.clone(), key.clone(), is_static), id);
            }
            groups.push(DispatchGroup { members, impls });
        }
        DispatchIndex { class_count: classes.len(), by_member, groups }
    }
}

/// Joins the return types of the bodies a call can reach into the one type every body returns.
/// The redeclared property slots (`redeclared_slots`) join their storage types the same way.
///
/// Equal types stay as they are; arrays of one shape join element-wise (an empty literal defers
/// to the populated body); every other disagreement is `mixed`.
pub(super) fn join_dispatch_return_types(types: &[PhpType]) -> PhpType {
    let first = &types[0];
    if types.iter().all(|ty| ty == first) {
        return first.clone();
    }
    if types.iter().all(|ty| matches!(ty, PhpType::Array(_))) {
        let element = types.iter().fold(PhpType::Never, |joined, ty| match ty {
            PhpType::Array(element) => PhpType::widen_array_branch_element(joined, (**element).clone()),
            _ => joined,
        });
        return PhpType::Array(Box::new(element));
    }
    if types.iter().all(|ty| matches!(ty, PhpType::AssocArray { .. })) {
        let mut key: Option<PhpType> = None;
        let mut value = PhpType::Never;
        for ty in types {
            if let PhpType::AssocArray { key: next_key, value: next_value } = ty {
                key = Some(match key {
                    Some(joined) => merge_array_key_types(joined, (**next_key).clone()),
                    None => (**next_key).clone(),
                });
                value = PhpType::widen_array_branch_element(value, (**next_value).clone());
            }
        }
        return PhpType::AssocArray {
            key: Box::new(key.unwrap_or(PhpType::Int)),
            value: Box::new(value),
        };
    }
    PhpType::Mixed
}

/// Names the register-level representation a value of `ty` is returned in, so two bodies that
/// return different types in one representation (two classes, an `int` beside an `int`) agree
/// while a scalar and a boxed cell, `?int` and `int`, or two array layouts do not.
fn return_abi(ty: &PhpType) -> String {
    match ty.codegen_repr() {
        PhpType::Object(_) => "object".to_string(),
        other => format!("{other:?}"),
    }
}

/// Returns whether every body of a dispatch group returns in one representation.
pub(super) fn return_abis_agree(types: &[PhpType]) -> bool {
    let Some(first) = types.first() else {
        return true;
    };
    let first = return_abi(first);
    types.iter().all(|ty| return_abi(ty) == first)
}

impl Checker {
    /// Records the return type a method body was inferred to have, for the dispatch groups.
    ///
    /// `Never` marks a body that cannot return, which takes no part in the agreement.
    pub(super) fn record_method_body_return(
        &mut self,
        impl_class: &str,
        key: &str,
        is_static: bool,
        body_return: PhpType,
    ) {
        self.method_body_returns
            .insert((impl_class.to_string(), key.to_string(), is_static), body_return);
    }

    /// Makes every class that can dispatch `key` to a body of `class_name` agree on one return.
    ///
    /// A call through a parent type is typed by the parent's signature while it can enter any
    /// overriding body, so a child returning another type than the parent's inference was read
    /// back as the parent's (a float's bits printed as an integer). Every undeclared signature
    /// in the group takes the joined type of the group's bodies. A body whose type is not known
    /// yet (not walked, or refused) leaves the group alone, as does a group with no overrider.
    pub(super) fn unify_dispatch_return(&mut self, class_name: &str, key: &str, is_static: bool) {
        let class_count = self.classes.len();
        if self
            .dispatch_group_index
            .as_ref()
            .is_none_or(|index| index.class_count != class_count)
        {
            self.dispatch_group_index = Some(DispatchIndex::build(&self.classes));
        }
        let Some(index) = self.dispatch_group_index.as_ref() else {
            return;
        };
        let Some(&group_id) = index.by_member.get(&(class_name.to_string(), key.to_string(), is_static))
        else {
            return;
        };
        let group = &index.groups[group_id];
        let mut types = Vec::with_capacity(group.impls.len());
        // The representations the members return in: the votes above plus the declaration of an
        // abstract method and of a body that never returns, which a caller through the parent
        // still reads the result of.
        let mut abi_types = Vec::with_capacity(group.impls.len());
        for impl_class in &group.impls {
            let Some(info) = self.classes.get(impl_class) else {
                return;
            };
            let is_abstract = if is_static {
                info.abstract_static_methods.contains(key)
            } else {
                info.abstract_methods.contains(key)
            };
            let declared_sig = method_tables(info, is_static)
                .0
                .get(key)
                .filter(|sig| sig.declared_return);
            if is_abstract {
                abi_types.extend(declared_sig.map(|sig| sig.return_type.clone()));
                continue;
            }
            match self
                .method_body_returns
                .get(&(impl_class.clone(), key.to_string(), is_static))
            {
                Some(PhpType::Never) => {
                    abi_types.extend(declared_sig.map(|sig| sig.return_type.clone()));
                }
                Some(ty) => {
                    types.push(ty.clone());
                    abi_types.push(ty.clone());
                }
                None => match declared_sig {
                    Some(sig) => {
                        types.push(sig.return_type.clone());
                        abi_types.push(sig.return_type.clone());
                    }
                    None => return,
                },
            }
        }
        if types.is_empty() {
            return;
        }
        let joined = join_dispatch_return_types(&types);
        // A declared body keeps its declaration, but a call through the parent still reads the
        // parent's representation: when the bodies return in different representations (a
        // scalar beside a boxed union, `?int` beside `int`), every declared signature that is
        // not already boxed returns the boxed `mixed` cell, so the one vtable slot has one ABI.
        let split = !return_abis_agree(&abi_types);
        let members = group.members.clone();
        for member in members {
            let Some(info) = self.classes.get_mut(&member) else {
                continue;
            };
            let table = if is_static { &mut info.static_methods } else { &mut info.methods };
            if let Some(sig) = table.get_mut(key) {
                if !sig.declared_return {
                    if sig.return_type != joined {
                        sig.return_type = joined.clone();
                    }
                } else if split && sig.return_type.codegen_repr() != PhpType::Mixed {
                    sig.return_type = PhpType::Mixed;
                }
            }
        }
    }
}

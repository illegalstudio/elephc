//! Purpose:
//! The module's class inheritance graph, built once and shared by every property-arm site.
//!
//! Called from:
//! - `codegen::shared_state::ModuleFacts`, which owns the one build per module.
//! - `codegen::lower_inst::objects::arm_groups` when it groups property arms.
//!
//! Key details:
//! - Parent names resolve through one PHP-key index of the class table. The per-site build used
//!   to lower every parent name again (`php_symbol_key`) and ask the shared name index per edge.
//! - `children` lists are sorted by class id so grouping stays deterministic.
//! - `depth` is bounded so a malformed cycle cannot hang the build.

use crate::fast_hash::FastMap;
use crate::ir::Module;

/// The class inheritance graph of the module, by class id.
pub(in crate::codegen) struct ClassGraph {
    parents: FastMap<u64, u64>,
    children: FastMap<u64, Vec<u64>>,
}


impl ClassGraph {
    /// Builds the graph from the module's class table.
    pub(in crate::codegen) fn for_module(module: &Module) -> Self {
        let by_key: FastMap<String, u64> = module
            .class_infos
            .iter()
            .map(|(name, info)| {
                (
                    crate::names::php_symbol_key(name.trim_start_matches('\\')),
                    info.class_id,
                )
            })
            .collect();
        let mut parents = FastMap::default();
        let mut children: FastMap<u64, Vec<u64>> = FastMap::default();
        for info in module.class_infos.values() {
            let Some(parent_name) = info.parent.as_deref() else {
                continue;
            };
            let key = crate::names::php_symbol_key(parent_name.trim_start_matches('\\'));
            let Some(&parent_id) = by_key.get(&key) else {
                continue;
            };
            if parent_id == info.class_id {
                continue;
            }
            parents.insert(info.class_id, parent_id);
            children.entry(parent_id).or_default().push(info.class_id);
        }
        for list in children.values_mut() {
            list.sort_unstable();
        }
        Self { parents, children }
    }

    /// The parent class id, when the class has a known parent.
    pub(in crate::codegen) fn parent(&self, class_id: u64) -> Option<u64> {
        self.parents.get(&class_id).copied()
    }

    /// The direct subclasses, in class-id order.
    pub(in crate::codegen) fn children(&self, class_id: u64) -> &[u64] {
        self.children.get(&class_id).map_or(&[], Vec::as_slice)
    }

    /// Whether any class extends this one.
    pub(in crate::codegen) fn has_children(&self, class_id: u64) -> bool {
        self.children.contains_key(&class_id)
    }

    /// The number of ancestors, bounded so a malformed cycle cannot hang the build.
    pub(in crate::codegen) fn depth(&self, class_id: u64) -> usize {
        let mut depth = 0;
        let mut current = class_id;
        while let Some(parent) = self.parent(current) {
            depth += 1;
            current = parent;
            if depth > 256 {
                break;
            }
        }
        depth
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The graph is one module fact: every ask returns the same instance, so the property-arm
    /// grouping no longer rebuilds it once per ladder.
    #[test]
    fn the_class_graph_is_one_fact_per_module() {
        let module = Module::new(crate::codegen::platform::Target::parse("linux-x86_64").unwrap());
        let shared = super::super::SharedCodegenState::for_module(&module);
        let first = shared.class_graph(&module);
        let second = shared.class_graph(&module);
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "the class graph was rebuilt instead of reading the module fact"
        );
    }
}

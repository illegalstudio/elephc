//! Purpose:
//! Holds the pure, label-free whole-module facts every codegen chunk asks for, behind one `Arc`
//! so that each fact is built once per module instead of once per chunk.
//!
//! Called from:
//! - `SharedCodegenState` accessors (`class_ancestors`, `non_public_static_base`, ...), which
//!   read their fact through `SharedCodegenState::facts`.
//! - `SharedCodegenState::module_preset` / `apply_module_preset`, which hand the same `Arc` to
//!   every parallel chunk.
//!
//! Key details:
//! - A fact lives here only if it is a pure function of the module and names no label, data
//!   entry or emitted helper: a chunk's state is dropped after its text is merged, so anything
//!   naming chunk-local output would dangle (see the notes on `touch_cache`).
//! - Every cell is a `OnceLock`, so concurrent chunks asking at once build the fact exactly
//!   once and the others wait for it; `builds` counts those constructions for the regression
//!   tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use crate::codegen::lower_inst::callables::{
    InstanceTargetSplit, NonPublicStaticIndex, NonPublicStaticMethod,
    RuntimeArrayInstanceMethodTarget,
};
use crate::codegen::lower_inst::reference_return_dispatch::ReferenceReturnIndex;
use crate::codegen::lower_inst::DynScopeGroups;
use crate::fast_hash::{FastMap, FastSet};

use super::module_callables::ModuleCallableIndex;

/// The immutable module facts shared by the main codegen state and every parallel chunk.
#[derive(Default)]
pub(in crate::codegen) struct ModuleFacts {
    /// Constructions performed so far, summed over every fact.
    builds: AtomicUsize,
    /// Which instance-method targets of the base are public, and the public ones alone.
    pub(super) instance_target_split: OnceLock<Arc<InstanceTargetSplit>>,
    /// Every module class's ancestors, nearest first.
    pub(super) class_ancestors: OnceLock<Arc<FastMap<String, Vec<String>>>>,
    /// Every by-reference physical method implementation, by method key.
    pub(super) reference_return_index: OnceLock<ReferenceReturnIndex>,
    /// The abstract classes by the method key they leave abstract.
    pub(super) abstract_classes_by_method: OnceLock<FastMap<String, Vec<String>>>,
    /// Whether the shared magic-set tail pays off.
    pub(super) magic_set_tail_worthwhile: OnceLock<bool>,
    /// Each class name -> the classes that inherit from it.
    pub(super) class_descendants: OnceLock<Arc<FastMap<String, Vec<String>>>>,
    /// The classes a `new $c(...)` can name, in class-id order.
    pub(in crate::codegen) dynamic_new_aot_classes: OnceLock<Arc<Vec<String>>>,
    /// How the class scopes group by their family relations for the runtime-name helpers.
    pub(super) dyn_scope_groups: OnceLock<Arc<DynScopeGroups>>,
    /// The scope-independent mixed hash arms.
    pub(super) mixed_hash_arm_base: OnceLock<Arc<Vec<(u64, Arc<str>, usize)>>>,
    /// The non-public static methods of the module.
    pub(super) non_public_static_base: OnceLock<Arc<Vec<NonPublicStaticMethod>>>,
    /// `non_public_static_base` grouped for scope lookup.
    pub(super) non_public_static_index: OnceLock<Arc<NonPublicStaticIndex>>,
    /// The instance-method targets of the module before scope filtering.
    pub(super) instance_method_target_base: OnceLock<Arc<Vec<RuntimeArrayInstanceMethodTarget>>>,
    /// Function, extern and public include-group names.
    pub(super) module_callable_index: OnceLock<ModuleCallableIndex>,
    /// For every class or interface name the ids of the classes that are one.
    pub(super) is_a_index: OnceLock<FastMap<String, Vec<u64>>>,
    /// The class inheritance graph, built once per module and shared by every property-arm site.
    pub(in crate::codegen) class_graph: OnceLock<Arc<super::class_graph::ClassGraph>>,
    /// Class names by PHP symbol key.
    pub(super) class_key_index: OnceLock<FastMap<String, String>>,
    /// Interface names by PHP symbol key.
    pub(super) interface_key_index: OnceLock<FastMap<String, String>>,
    /// Trait positions in `trait_table.names` by PHP symbol key.
    pub(super) trait_key_index: OnceLock<FastMap<String, usize>>,
    /// Enum names by PHP symbol key.
    pub(super) enum_key_index: OnceLock<FastMap<String, String>>,
    /// The literal builtin-name gate, with the string-pool length it was built for.
    literal_builtin_gate: RwLock<Option<(usize, Arc<FastSet<String>>)>>,
}

#[cfg(test)]
std::thread_local! {
    /// The most constructions any `ModuleFacts` of this thread had when it was dropped: the main
    /// codegen thread drops the shared instance last, after every chunk finished.
    pub(crate) static LAST_FACT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Parallel chunks merged by this thread's codegen pass.
    pub(crate) static CHUNKS_MERGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Drop for ModuleFacts {
    /// Records the final construction count for the regression tests.
    fn drop(&mut self) {
        let builds = self.builds();
        LAST_FACT_BUILDS.with(|last| last.set(last.get().max(builds)));
    }
}

impl ModuleFacts {
    /// Returns `cell`'s value, building it with `build` the first time anyone asks.
    pub(in crate::codegen) fn get<'a, T>(&self, cell: &'a OnceLock<T>, build: impl FnOnce() -> T) -> &'a T {
        cell.get_or_init(|| {
            self.builds.fetch_add(1, Ordering::Relaxed);
            build()
        })
    }

    /// The number of constructions performed so far.
    #[cfg(test)]
    pub(in crate::codegen) fn builds(&self) -> usize {
        self.builds.load(Ordering::Relaxed)
    }

    /// The literal builtin-name gate of a string pool of `pool_len` entries.
    ///
    /// A module copy only appends to the pool, so within one compilation an equal length is an
    /// equal pool; a gate built for another length is replaced.
    pub(super) fn literal_builtin_gate(
        &self,
        pool_len: usize,
        build: impl FnOnce() -> FastSet<String>,
    ) -> Arc<FastSet<String>> {
        if let Ok(cached) = self.literal_builtin_gate.read() {
            if let Some((len, set)) = cached.as_ref() {
                if *len == pool_len {
                    return set.clone();
                }
            }
        }
        self.builds.fetch_add(1, Ordering::Relaxed);
        let set = Arc::new(build());
        if let Ok(mut cached) = self.literal_builtin_gate.write() {
            *cached = Some((pool_len, set.clone()));
        }
        set
    }
}

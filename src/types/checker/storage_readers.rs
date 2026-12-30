//! Purpose:
//! Keeps the inferred signatures of functions in step with the class storage their bodies read.
//!
//! Called from:
//! - `crate::types::checker::inference::objects::{access, methods}`, which record the reads.
//! - `crate::types::checker::functions::resolution::signature` and
//!   `crate::types::checker::method_pass`, which drop the reads of a body they walk again.
//! - `crate::types::checker::driver::check_types_impl()` through `settle_storage_readers()`.
//!
//! Key details:
//! - An untyped property widens when a later store does not fit its default, and an inferred
//!   method return widens with it. `function rd(P $p) { return $p->i; }` walked before that store
//!   would keep returning `int`, and its callers would cast the stored value.
//! - A read is stale when the type recorded for it is not the current one. The first type a walk
//!   read is kept, so a body that widens a slot after reading it is stale as well.
//! - A repeated walk never fails a function that already checked: its signature is restored.

use std::collections::{BTreeSet, HashMap};

use crate::errors::CompileError;
use crate::types::{traits::FlattenedClass, PhpType};

use super::Checker;

/// Rounds one settling may spend. Storage only widens, but mutually dependent inferred returns
/// could otherwise keep changing each other.
const MAX_SETTLE_ROUNDS: usize = 8;

/// One piece of class storage, or one inferred method return, that a body reads by name.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum StorageRead {
    /// An instance property, looked up on the receiver class.
    Property { class: String, name: String },
    /// A static property, looked up on the receiver class.
    StaticProperty { class: String, name: String },
    /// The inferred return of an instance method, keyed by its case-folded name.
    MethodReturn { class: String, method: String },
    /// The inferred return of a static method, keyed by its case-folded name.
    StaticMethodReturn { class: String, method: String },
}

/// The storage each body read during its latest walk, with the type it read.
///
/// The reader is a function name, or `None` for every body that is not a function: methods and
/// the top-level program are walked again as a whole.
pub(crate) type StorageReads = HashMap<Option<String>, HashMap<StorageRead, PhpType>>;

impl Checker {
    /// Records that the body being walked reads `read` as `ty`, unless it already read it.
    pub(super) fn record_storage_read(&self, read: StorageRead, ty: &PhpType) {
        self.storage_reads
            .borrow_mut()
            .entry(self.current_function.clone())
            .or_default()
            .entry(read)
            .or_insert_with(|| ty.clone());
    }

    /// Records the inferred returns a call of `method_key` on `class` reads. A declared return
    /// never changes and is not recorded.
    pub(super) fn record_method_return_read(&self, class: &str, method_key: &str) {
        let Some(info) = self.classes.get(class) else {
            return;
        };
        if let Some(sig) = info.methods.get(method_key).filter(|sig| !sig.declared_return) {
            let read = StorageRead::MethodReturn {
                class: class.to_string(),
                method: method_key.to_string(),
            };
            self.record_storage_read(read, &sig.return_type);
        }
        if let Some(sig) = info.static_methods.get(method_key).filter(|sig| !sig.declared_return) {
            let read = StorageRead::StaticMethodReturn {
                class: class.to_string(),
                method: method_key.to_string(),
            };
            self.record_storage_read(read, &sig.return_type);
        }
    }

    /// Forgets what `reader` read, before its body is walked again.
    pub(super) fn forget_storage_reads(&self, reader: Option<&str>) {
        self.storage_reads.borrow_mut().remove(&reader.map(str::to_string));
    }

    /// Returns the type `read` has now, or `None` when the class no longer exposes it.
    fn current_storage_type(&self, read: &StorageRead) -> Option<&PhpType> {
        match read {
            StorageRead::Property { class, name } => {
                self.classes.get(class)?.visible_property(name).map(|(_, (_, ty))| ty)
            }
            StorageRead::StaticProperty { class, name } => self
                .classes
                .get(class)?
                .static_properties
                .iter()
                .find(|(property, _)| property == name)
                .map(|(_, ty)| ty),
            StorageRead::MethodReturn { class, method } => {
                self.classes.get(class)?.methods.get(method).map(|sig| &sig.return_type)
            }
            StorageRead::StaticMethodReturn { class, method } => {
                self.classes.get(class)?.static_methods.get(method).map(|sig| &sig.return_type)
            }
        }
    }

    /// Reports whether any of `reads` has another type than the one recorded.
    fn storage_reads_are_stale(&self, reads: &HashMap<StorageRead, PhpType>) -> bool {
        reads
            .iter()
            .any(|(read, seen)| self.current_storage_type(read).is_some_and(|now| now != seen))
    }

    /// Returns the completed functions that read storage whose type changed since, in name order.
    fn stale_storage_reader_functions(&self) -> BTreeSet<String> {
        self.storage_reads
            .borrow()
            .iter()
            .filter_map(|(reader, reads)| reader.as_ref().map(|reader| (reader, reads)))
            .filter(|(reader, reads)| {
                self.completed_function_signatures.contains(*reader)
                    && self.storage_reads_are_stale(reads)
            })
            .map(|(reader, _)| reader.clone())
            .collect()
    }

    /// Reports whether a method or the top-level program read storage that changed since.
    fn other_storage_readers_are_stale(&self) -> bool {
        self.storage_reads
            .borrow()
            .get(&None)
            .is_some_and(|reads| self.storage_reads_are_stale(reads))
    }

    /// Walks stale functions and then methods again until every inferred return agrees with the
    /// storage it was read from. Returns whether anything was walked, so the caller can repeat
    /// the top-level pass.
    ///
    /// `method_errors` holds the errors of the latest method pass and is replaced by each
    /// repetition; `errors` receives an include variant group that stopped agreeing.
    pub(super) fn settle_storage_readers(
        &mut self,
        methods_to_check: &[FlattenedClass],
        method_errors: &mut Vec<CompileError>,
        errors: &mut Vec<CompileError>,
    ) -> Result<bool, CompileError> {
        let mut settled_any = false;
        for _ in 0..MAX_SETTLE_ROUNDS {
            let stale = self.stale_storage_reader_functions();
            let returns_changed = !stale.is_empty() && {
                // Function bodies are first walked from the top level, with the barrier off.
                let barrier = std::mem::replace(&mut self.eval_barrier_active, false);
                let refreshed = self.refresh_function_signatures(stale);
                self.eval_barrier_active = barrier;
                // A repeated walk infers the placeholder return this pass replaces.
                self.widen_dynamic_only_passthrough_returns();
                refreshed.unwrap_or_else(|error| {
                    errors.extend(error.flatten());
                    true
                })
            };
            if !returns_changed && !self.other_storage_readers_are_stale() {
                break;
            }
            settled_any = true;
            method_errors.clear();
            self.type_check_methods_until_stable(methods_to_check, method_errors)?;
        }
        Ok(settled_any)
    }
}

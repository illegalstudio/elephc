//! Purpose:
//! Links a stack-pinned inventory of temporary native cell owners to an activation chain.
//!
//! Called from:
//! - Foreign runtimes with suspended-stack collector callbacks.
//!
//! Key details:
//! - The visitor lends actual pointer-field addresses for the duration of traversal.
//! - The guard unlinks before either its pinned storage or its owner inventory expires.

use crate::owner_layout::ExtendedActivation;
use crate::runtime_owners::{
    CleanupErrorPolicy, ReleaseOrder, RuntimeCell, RuntimeCellHandle, RuntimeOwnerBatch,
    RuntimeOwnerReplacement, RuntimeOwnerSlot, RuntimeOwners, with_runtime_operand_slots,
};
use std::{cell::UnsafeCell, ffi::c_void, marker::{PhantomData, PhantomPinned}, pin::Pin};

/// Native operations for publishing, visiting and detaching an owner inventory.
#[derive(Clone, Copy)]
pub struct OwnerFrameHooks {
    /// Links the activation with its pure visitor and inventory address.
    pub enter: unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*const c_void, *mut c_void), *const c_void),
    /// Unlinks the given activation without executing guest code.
    pub leave: unsafe extern "C" fn(*mut c_void),
    /// Records one owning field in the current collector traversal.
    pub visit_slot: unsafe extern "C" fn(*const *mut RuntimeCell, *mut c_void),
}

/// Extended activation storage, immobile while the native chain links to it.
struct NativeOwnerFrame {
    storage: UnsafeCell<ExtendedActivation>,
    _pin: PhantomPinned,
}

/// Binds the owning inventory and visitor for the life of the activation.
struct Inventory<'a, T> {
    owners: &'a T,
    visit_slot: unsafe extern "C" fn(*const *mut RuntimeCell, *mut c_void),
}

/// Mutable inventory addressed only while its owning thread is suspended in a runtime callback.
struct MutableInventory<T> {
    owners: *mut T,
    visit_slot: unsafe extern "C" fn(*const *mut RuntimeCell, *mut c_void),
}

/// Unlinks the activation before the pinned stack words can go out of scope.
struct NativeOwnerFrameGuard<'a> {
    record: *mut c_void,
    leave: unsafe extern "C" fn(*mut c_void),
    _borrow: PhantomData<&'a mut NativeOwnerFrame>,
}

impl Drop for NativeOwnerFrameGuard<'_> {
    /// Splices out this record, including when the Rust closure panics.
    #[inline]
    fn drop(&mut self) { unsafe { (self.leave)(self.record); } }
}

/// Publishes a live Rust inventory during the scoped operation.
///
/// # Safety
/// Hooks must use the shared activation layout, unlink the exact record in `leave`, and
/// traverse only while the inventory is live and unchanged. They cannot unwind through FFI
/// or keep any borrowed data or slot addresses after traversal.
#[inline]
pub unsafe fn with_owner_frame<T: RuntimeOwners, R>(
    owners: &T,
    hooks: OwnerFrameHooks,
    consume: impl FnOnce() -> R,
) -> R {
    let mut frame = std::pin::pin!(NativeOwnerFrame { storage: UnsafeCell::default(), _pin: PhantomPinned });
    let inventory = Inventory { owners, visit_slot: hooks.visit_slot };
    let _guard = NativeOwnerFrameGuard::link(frame.as_mut(), &inventory, hooks);
    consume()
}

/// Stages operands in source order and keeps the initialized prefix visible during evaluation.
/// An already evaluated leading operand joins the same batch and is retired in caller order.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. Evaluation transfers an independent
/// owner per operand. `consume` borrows the operands, and `finish` retires their owners.
pub unsafe fn with_evaluated_runtime_operands<A, R, E, S>(
    arguments: impl ExactSizeIterator<Item = A>,
    leading: Option<RuntimeCellHandle>,
    hooks: Option<OwnerFrameHooks>,
    state: &mut S,
    mut evaluate: impl FnMut(&mut S, A) -> Result<RuntimeCellHandle, E>,
    consume: impl FnOnce(&mut S, &[RuntimeCellHandle]) -> Result<R, E>,
    finish: impl FnOnce(&mut S, Result<R, E>, &[RuntimeCellHandle]) -> Result<R, E>,
) -> Result<R, E> {
    with_runtime_operand_slots(arguments.len() + usize::from(leading.is_some()), |slots| {
        let mut initialized = 0;
        if let Some(leading) = leading {
            slots[0] = leading;
            initialized = 1;
        }
        let prepared = (|| {
            for argument in arguments {
                let prefix = &slots[..initialized];
                let value = match (hooks, prefix.is_empty()) {
                    (Some(hooks), false) => unsafe {
                        with_owner_frame(&prefix, hooks, || evaluate(state, argument))
                    },
                    _ => evaluate(state, argument),
                }?;
                slots[initialized] = value;
                initialized += 1;
            }
            Ok(())
        })();
        let operands = &slots[..initialized];
        let result = prepared.and_then(|()| match (hooks, operands.is_empty()) {
            (Some(hooks), false) => unsafe {
                with_owner_frame(&operands, hooks, || consume(state, operands))
            },
            _ => consume(state, operands),
        });
        finish(state, result, operands)
    })
}

/// Retires a batch while keeping its not-yet-released slots collector-visible.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. The release callback assumes
/// responsibility for the current cell at detachment and must keep it live as needed.
pub unsafe fn retire_owner_batch<E>(
    owners: &RuntimeOwnerBatch,
    hooks: Option<OwnerFrameHooks>,
    order: ReleaseOrder,
    errors: CleanupErrorPolicy,
    mut release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
) -> Result<(), E> {
    if owners.len() <= 1 {
        return match owners.take_at(0) {
            Some(cell) => {
                let result = release(cell);
                if errors == CleanupErrorPolicy::Ignore { Ok(()) } else { result }
            }
            None => Ok(()),
        };
    }
    if let Some(hooks) = hooks {
        unsafe { with_owner_frame(owners, hooks, || owners.release(order, errors, release)) }
    } else {
        owners.release(order, errors, release)
    }
}

/// Acquires new object children, publishes them together, and retires the displaced owners.
///
/// A failed retain or publication retires the staged owners before returning. Cleanup errors
/// take precedence, as the host may need to surface a native exception from that release.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. Retain returns an independently owned
/// cell, and release consumes the entire detached batch.
pub unsafe fn attach_object_children<S, E>(
    identity: u64,
    children: &[RuntimeCellHandle],
    hooks: Option<OwnerFrameHooks>,
    state: &mut S,
    mut retain: impl FnMut(&mut S, RuntimeCellHandle) -> Result<RuntimeCellHandle, E>,
    mut release: impl FnMut(&mut S, RuntimeOwnerBatch) -> Result<(), E>,
    publication_error: E,
) -> Result<(), E> {
    let staged = crate::runtime_owners::StagedRuntimeOwners::default();
    let attach = || {
        for &child in children {
            match retain(state, child) {
                Ok(owner) => { staged.stage(owner); }
                Err(error) => {
                    release(state, staged.take_all())?;
                    return Err(error);
                }
            }
        }
        match crate::object_owners::replace(identity, staged.take_all()) {
            Ok(Some(previous)) => release(state, previous),
            Ok(None) => Ok(()),
            Err(unpublished) => {
                release(state, unpublished)?;
                Err(publication_error)
            }
        }
    };
    match hooks {
        Some(hooks) => unsafe { with_owner_frame(&staged, hooks, attach) },
        None => attach(),
    }
}

/// Chooses which failure a result cleanup transaction returns.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResultErrorPrecedence {
    /// Preserve an operation error, then the cleanup error if discarding the result also fails.
    Operation,
    /// Prefer the last failure from cleanup or discarding the result.
    Cleanup,
}

/// Keeps a successful result visible during cleanup, then transfers it or detaches it for discard.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. The discard callback consumes its detached
/// cell and must keep it live as needed.
pub unsafe fn finish_result_with_cleanup<T: RuntimeOwners, E, S>(
    result: Result<T, E>,
    hooks: Option<OwnerFrameHooks>,
    precedence: ResultErrorPrecedence,
    state: &mut S,
    cleanup: impl FnOnce(&mut S) -> Result<(), E>,
    discard: impl FnOnce(&mut S, T) -> Result<(), E>,
) -> Result<T, E> {
    let output = match result {
        Ok(output) => output,
        Err(error) => {
            let cleaned = cleanup(state);
            return match precedence {
                ResultErrorPrecedence::Operation => Err(error),
                ResultErrorPrecedence::Cleanup => cleaned.and(Err(error)),
            };
        }
    };
    let cleaned = match hooks {
        Some(hooks) => unsafe { with_owner_frame(&output, hooks, || cleanup(state)) },
        None => cleanup(state),
    };
    if let Err(error) = cleaned {
        let discarded = discard(state, output);
        if precedence == ResultErrorPrecedence::Cleanup {
            discarded?;
        }
        return Err(error);
    }
    Ok(output)
}

/// Keeps an input owner visible during a borrowing callback, then retires it on every outcome.
///
/// The callback returns an ordinary Rust result. It must root any independent runtime owners
/// that need to survive input retirement.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. The release callback assumes
/// responsibility for the detached cell during any further runtime calls.
pub unsafe fn consume_runtime_cell<R, E, S>(
    cell: RuntimeCellHandle,
    hooks: Option<OwnerFrameHooks>,
    state: &mut S,
    consume: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<R, E>,
    release: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<(), E>,
) -> Result<R, E> {
    let owner = RuntimeOwnerSlot::new(cell);
    let invoke = || consume(state, owner.borrowed());
    let result = match hooks {
        Some(hooks) => unsafe { with_owner_frame(&owner, hooks, invoke) },
        None => invoke(),
    };
    let cleanup = owner.take_optional().filter(|cell| !cell.is_borrowed())
        .map_or(Ok(()), |cell| release(state, cell));
    result.and_then(|value| cleanup.map(|()| value))
}

/// Installs a replacement in an already published owner slot before retiring its previous lease.
///
/// The caller must keep the slot visible to the collector through the release callback.
pub fn replace_published_runtime_cell<E>(
    slot: &mut RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    release: impl FnOnce(RuntimeCellHandle) -> Result<(), E>,
) -> Result<(), E> {
    let previous = std::mem::replace(slot, replacement);
    if previous.is_borrowed() { Ok(()) } else { release(previous) }
}

/// Lends a source cell to a callback and keeps its replacement visible through source retirement.
///
/// # Safety
/// If supplied, hooks must satisfy `with_owner_frame`. The release callback owns each detached
/// cell and must keep it live during any subsequent runtime calls.
pub unsafe fn replace_runtime_cell<E, S>(
    source: RuntimeCellHandle,
    hooks: Option<OwnerFrameHooks>,
    state: &mut S,
    transform: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<Option<RuntimeCellHandle>, E>,
    acquire: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<RuntimeCellHandle, E>,
    release: impl FnMut(&mut S, RuntimeCellHandle) -> Result<(), E>,
) -> Result<Option<RuntimeCellHandle>, E> {
    let owner = RuntimeOwnerReplacement::new(source);
    let run = || {
        let result = transform(state, owner.borrowed());
        owner.finish_optional(result, state, acquire, release)
    };
    match hooks {
        Some(hooks) => unsafe { with_owner_frame(&owner, hooks, run) },
        None => run(),
    }
}

/// Publishes an inventory whose contents may change between runtime suspension points.
///
/// # Safety
/// Hooks must satisfy `with_owner_frame` and invoke the visitor only while `consume` is
/// suspended, never concurrently with a mutation. The inventory object itself must remain at
/// the same address until `leave` returns. Traversal cannot retain references or slot addresses.
#[inline]
pub unsafe fn with_mutable_owner_frame<T: RuntimeOwners, R>(
    owners: &mut T,
    hooks: OwnerFrameHooks,
    consume: impl FnOnce(&mut T) -> R,
) -> R {
    let frame = std::pin::pin!(NativeOwnerFrame { storage: UnsafeCell::default(), _pin: PhantomPinned });
    let inventory = MutableInventory {
        owners: std::ptr::from_mut(owners),
        visit_slot: hooks.visit_slot,
    };
    let record = frame.as_ref().get_ref().storage.get().cast();
    unsafe {
        (hooks.enter)(
            record,
            visit_mutable::<T>,
            std::ptr::from_ref(&inventory).cast(),
        );
    }
    let _guard = NativeOwnerFrameGuard {
        record,
        leave: hooks.leave,
        _borrow: PhantomData,
    };
    consume(owners)
}

impl<'a> NativeOwnerFrameGuard<'a> {
    /// Ties the lifetime of the frame and inventory to the native link.
    #[inline]
    fn link<T: RuntimeOwners>(
        frame: Pin<&'a mut NativeOwnerFrame>,
        inventory: &'a Inventory<'_, T>, hooks: OwnerFrameHooks,
    ) -> Self {
        let record = frame.as_ref().get_ref().storage.get().cast();
        unsafe { (hooks.enter)(record, visit::<T>, std::ptr::from_ref(inventory).cast()); }
        Self { record, leave: hooks.leave, _borrow: PhantomData }
    }
}

/// Reads the current inventory and lends every owning slot to the active traversal.
///
/// # Safety
/// The caller must pass the live inventory and a context accepted by its pure slot callback.
unsafe extern "C" fn visit<T: RuntimeOwners>(data: *const c_void, context: *mut c_void) {
    let inventory = unsafe { &*data.cast::<Inventory<'_, T>>() };
    inventory.owners.visit_owned_slots(&mut |slot| unsafe { (inventory.visit_slot)(slot, context); });
}

/// Reads the inventory's current shape after the mutating thread has suspended.
///
/// # Safety
/// The caller must pass the live mutable inventory while no mutation is in progress.
unsafe extern "C" fn visit_mutable<T: RuntimeOwners>(data: *const c_void, context: *mut c_void) {
    let inventory = unsafe { &*data.cast::<MutableInventory<T>>() };
    let owners = unsafe { &*inventory.owners };
    owners.visit_owned_slots(&mut |slot| unsafe { (inventory.visit_slot)(slot, context); });
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    use super::*;
    use crate::runtime_owners::RuntimeCellHandle;
    use std::cell::Cell;

    thread_local! {
        static ACTIVE_VISITOR: Cell<Option<unsafe extern "C" fn(*const c_void, *mut c_void)>> = const { Cell::new(None) };
        static ACTIVE_DATA: Cell<*const c_void> = const { Cell::new(std::ptr::null()) };
    }

    /// Captures the frame visitor so the test can simulate a suspended collector traversal.
    unsafe extern "C" fn enter_test_frame(
        _record: *mut c_void,
        visitor: unsafe extern "C" fn(*const c_void, *mut c_void),
        data: *const c_void,
    ) {
        ACTIVE_VISITOR.set(Some(visitor));
        ACTIVE_DATA.set(data);
    }

    /// Clears the simulated native activation link.
    unsafe extern "C" fn leave_test_frame(_record: *mut c_void) {
        ACTIVE_VISITOR.set(None);
        ACTIVE_DATA.set(std::ptr::null());
    }

    /// Appends the currently visible owner value to the traversal result.
    unsafe extern "C" fn record_test_slot(slot: *const *mut RuntimeCell, context: *mut c_void) {
        let seen = unsafe { &mut *context.cast::<Vec<usize>>() };
        seen.push(unsafe { *slot } as usize);
    }

    /// Runs the linked visitor exactly as the native collector would at a suspension point.
    fn collect_test_slots() -> Vec<usize> {
        let mut seen = Vec::new();
        let visitor = ACTIVE_VISITOR.get().expect("the owner frame is linked");
        let data = ACTIVE_DATA.get();
        unsafe { visitor(data, std::ptr::from_mut(&mut seen).cast()); }
        seen
    }

    /// A leading owner stays visible during evaluation and joins successful and partial cleanup.
    #[test]
    fn evaluated_runtime_operands_publish_and_retire_the_initialized_prefix() {
        let hooks = OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        };
        let leading = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        for fail in [false, true] {
            let mut retired = Vec::new();
            let result = unsafe {
                with_evaluated_runtime_operands(
                    [16usize, 24].into_iter(), Some(leading), Some(hooks), &mut retired,
                    |_, address| {
                        if address == 16 {
                            assert_eq!(collect_test_slots(), [8]);
                        } else {
                            assert_eq!(collect_test_slots(), [8, 16]);
                            if fail { return Err("operand failed"); }
                        }
                        Ok(RuntimeCellHandle::from_raw(address as *mut RuntimeCell))
                    },
                    |_, operands| {
                        assert!(!fail);
                        assert_eq!(collect_test_slots(), [8, 16, 24]);
                        Ok(operands.len())
                    },
                    |retired, result, operands| {
                        assert!(ACTIVE_VISITOR.get().is_none());
                        retired.extend(operands.iter().map(|operand| operand.as_ptr() as usize));
                        result
                    },
                )
            };
            if fail {
                assert_eq!(result, Err("operand failed"));
                assert_eq!(retired, [8, 16]);
            } else {
                assert_eq!(result, Ok(3));
                assert_eq!(retired, [8, 16, 24]);
            }
        }
    }

    /// A failed receiver release observes the rooted successor and retires it exactly once.
    #[test]
    fn replacement_is_rooted_and_discarded_when_source_release_fails() {
        let source = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let successor = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let hooks = OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        };
        let mut released = Vec::new();
        let result = unsafe {
            replace_runtime_cell(
                source, Some(hooks), &mut released,
                |_, source| {
                    assert!(source.is_borrowed());
                    assert_eq!(collect_test_slots(), [8]);
                    Ok(Some(successor))
                },
                |_, _| panic!("the successor already carries an owner"),
                |released, cell| {
                    released.push(cell);
                    if cell == source {
                        assert_eq!(collect_test_slots(), [16]);
                        Err("source release")
                    } else {
                        assert!(collect_test_slots().is_empty());
                        Ok(())
                    }
                },
            )
        };
        assert_eq!(result, Err("source release"));
        assert_eq!(released, [source, successor]);
        assert!(ACTIVE_VISITOR.get().is_none());
    }

    /// A mutable owner frame exposes additions and removals made between traversals.
    #[test]
    fn mutable_owner_frame_visits_the_current_inventory_shape() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let mut owners = vec![first];
        let hooks = OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        };

        unsafe {
            with_mutable_owner_frame(&mut owners, hooks, |owners| {
                assert_eq!(collect_test_slots(), [8]);
                owners.push(second);
                assert_eq!(collect_test_slots(), [8, 16]);
                owners.remove(0);
                assert_eq!(collect_test_slots(), [16]);
            });
        }
        assert!(ACTIVE_VISITOR.get().is_none());
    }

    /// Replacement updates the collector's view before releasing the displaced argument.
    #[test]
    fn published_cell_replacement_updates_roots_before_retirement() {
        let borrowed = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell).borrowed();
        let first = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        let mut owners = vec![borrowed];
        let hooks = OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        };
        unsafe {
            with_mutable_owner_frame(&mut owners, hooks, |owners| {
                assert!(collect_test_slots().is_empty());
                let borrowed_result: Result<(), &str> = replace_published_runtime_cell(&mut owners[0], first, |_| {
                    panic!("a borrowed cell does not carry a lease")
                });
                assert_eq!(borrowed_result, Ok(()));
                assert_eq!(collect_test_slots(), [16]);
                let result = replace_published_runtime_cell(&mut owners[0], second, |old| {
                    assert_eq!(old, first);
                    assert_eq!(collect_test_slots(), [24]);
                    Err("release failed")
                });
                assert_eq!(result, Err("release failed"));
                assert_eq!(owners[0], second);
            });
        }
        assert!(ACTIVE_VISITOR.get().is_none());
    }

    /// Detached batch cleanup exposes only surviving owners and skips the frame for one cell.
    #[test]
    fn retired_owner_batch_roots_remaining_cells() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let hooks = || Some(OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        });
        let batch = RuntimeOwnerBatch::new([first, second]);
        let mut retired = Vec::new();
        let result = unsafe {
            retire_owner_batch(&batch, hooks(), ReleaseOrder::Reverse, CleanupErrorPolicy::First, |cell| {
                if cell == second {
                    assert_eq!(collect_test_slots(), [8]);
                } else {
                    assert!(collect_test_slots().is_empty());
                }
                retired.push(cell);
                Err(cell)
            })
        };
        assert_eq!(retired, [second, first]);
        assert_eq!(result, Err(second));
        assert!(ACTIVE_VISITOR.get().is_none());
        let singleton = RuntimeOwnerBatch::new([first]);
        let result = unsafe {
            retire_owner_batch(&singleton, hooks(), ReleaseOrder::Forward, CleanupErrorPolicy::Ignore, |cell| {
                assert!(ACTIVE_VISITOR.get().is_none());
                assert_eq!(cell, first);
                Err(cell)
            })
        };
        assert_eq!(result, Ok(()));
        assert!(singleton.take_at(0).is_none());
    }

    /// Cleanup sees an owned result until the transaction detaches it for discard.
    #[test]
    fn result_cleanup_roots_the_owner_until_discard() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        for (precedence, expected) in [
            (ResultErrorPrecedence::Operation, "cleanup"),
            (ResultErrorPrecedence::Cleanup, "discard"),
        ] {
            let hooks = OwnerFrameHooks {
                enter: enter_test_frame,
                leave: leave_test_frame,
                visit_slot: record_test_slot,
            };
            let result = unsafe {
                finish_result_with_cleanup(
                    Ok(cell), Some(hooks), precedence, &mut (),
                    |_| {
                        assert_eq!(collect_test_slots(), [8]);
                        Err("cleanup")
                    },
                    |_, taken| {
                        assert_eq!(taken, cell);
                        assert!(ACTIVE_VISITOR.get().is_none());
                        Err("discard")
                    },
                )
            };
            assert_eq!(result, Err(expected));
            assert!(ACTIVE_VISITOR.get().is_none());
        }
    }

    /// An input remains visible until its callback fails and is detached before retirement.
    #[test]
    fn consumed_cell_is_rooted_during_callback_and_released_after_failure() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let hooks = OwnerFrameHooks {
            enter: enter_test_frame,
            leave: leave_test_frame,
            visit_slot: record_test_slot,
        };
        let result: Result<(), &str> = unsafe {
            consume_runtime_cell(
                cell, Some(hooks), &mut (),
                |_, borrowed| {
                    assert!(borrowed.is_borrowed());
                    assert_eq!(borrowed, cell);
                    assert_eq!(collect_test_slots(), [8]);
                    Err("callback")
                },
                |_, owned| {
                    assert!(!owned.is_borrowed());
                    assert_eq!(owned, cell);
                    assert!(ACTIVE_VISITOR.get().is_none());
                    Err("release")
                },
            )
        };
        assert_eq!(result, Err("callback"));
    }

    /// Operation errors still run cleanup and do not supply a result to the discard callback.
    #[test]
    fn result_cleanup_respects_failure_precedence() {
        for (precedence, expected) in [
            (ResultErrorPrecedence::Operation, "operation"),
            (ResultErrorPrecedence::Cleanup, "cleanup"),
        ] {
            let result: Result<RuntimeCellHandle, &str> = unsafe {
                finish_result_with_cleanup(
                    Err("operation"), None, precedence, &mut (),
                    |_| Err("cleanup"),
                    |_, _| panic!("a failed operation has no result"),
                )
            };
            assert_eq!(result, Err(expected));
        }
    }
}

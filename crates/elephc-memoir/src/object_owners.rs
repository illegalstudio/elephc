//! Purpose:
//! Stores retained child cells that follow the lifetime of a native object.
//!
//! Called from:
//! - Magician closure construction and the native GC/free bridge hooks.
//!
//! Key details:
//! - Replacement and removal transfer owners out of the lock for explicit release.
//! - Cell addresses do not keep an eval context live.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::runtime_owners::{RuntimeAddressOwner, RuntimeCellHandle, RuntimeOwnerBatch};

static OBJECT_OWNERS: OnceLock<Mutex<HashMap<u64, Vec<RuntimeAddressOwner>>>> = OnceLock::new();

/// Returns the process-local registry of independently retained child cells.
fn owners() -> &'static Mutex<HashMap<u64, Vec<RuntimeAddressOwner>>> {
    OBJECT_OWNERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Erases detached cell owners for Send-safe storage behind the process mutex.
fn erase(retained: RuntimeOwnerBatch) -> Vec<RuntimeAddressOwner> {
    retained.into_iter().map(RuntimeAddressOwner::new).collect()
}

/// Restores detached cleanup obligations after removing them from the process mutex.
fn restore(retained: Vec<RuntimeAddressOwner>) -> RuntimeOwnerBatch {
    retained
        .into_iter()
        .map(RuntimeAddressOwner::into_owned)
        .collect()
}

/// Publishes already-retained children, transferring displaced owners to the caller.
///
/// If publication fails, returns the input owners instead so the caller can retire them.
pub fn replace(
    identity: u64,
    retained: RuntimeOwnerBatch,
) -> Result<Option<RuntimeOwnerBatch>, RuntimeOwnerBatch> {
    let retained = erase(retained);
    match owners().lock() {
        Ok(mut owners) => Ok(owners.insert(identity, retained).map(restore)),
        Err(_) => Err(restore(retained)),
    }
}

/// Borrows one GC edge from a live object without changing its refcount.
pub fn child(identity: u64, index: usize) -> Option<RuntimeCellHandle> {
    owners().lock().ok()?.get(&identity)?.get(index).map(RuntimeAddressOwner::borrowed)
}

/// Detaches the object's children so any recursive retirement runs outside the lock.
pub fn take(identity: u64) -> Option<RuntimeOwnerBatch> {
    owners().lock().ok()?.remove(&identity).map(restore)
}

/// Tracks the context to notify when a native identity is retired.
/// Neither the identity nor the registered context is kept alive by this table.
#[derive(Default)]
pub struct WeakIdentityOwners(HashMap<u64, usize>);

impl WeakIdentityOwners {
    /// Records the context of the current identity registration.
    pub fn register(&mut self, identity: u64, context: usize) {
        self.0.insert(identity, context);
    }

    /// Borrows the address of the current context without extending its lifetime.
    pub fn owner(&self, identity: u64) -> Option<usize> {
        self.0.get(&identity).copied()
    }

    /// Detaches the registered context before invoking its retirement hook.
    pub fn take(&mut self, identity: u64) -> Option<usize> {
        self.0.remove(&identity)
    }

    /// Clears a registration only if it still belongs to the calling context.
    pub fn clear_if_owned(&mut self, identity: u64, context: usize) {
        if let std::collections::hash_map::Entry::Occupied(entry) = self.0.entry(identity) {
            if *entry.get() == context {
                entry.remove();
            }
        }
    }

    /// Untracks a context before the caller reclaims its storage.
    pub fn untrack_context(&mut self, context: usize) {
        self.0.retain(|_, owner| *owner != context);
    }
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    use super::*;
    use crate::runtime_owners::RuntimeCell;

    /// Failed child acquisition keeps the previous registry entry and retires the staged batch.
    #[test]
    fn object_child_attachment_rolls_back_before_replacing_the_registry_entry() {
        let identity = 0x6f62_6a65_6374_0002;
        let old = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let first = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        assert!(matches!(replace(identity, RuntimeOwnerBatch::new([old])), Ok(None)));

        let mut retired = Vec::new();
        // This test uses fabricated cell identities and does not install native activation hooks.
        let result = unsafe {
            crate::runtime_owner_frame::attach_object_children(
                identity, &[first, second], None, &mut retired,
                |_, cell| if cell == second { Err("retain failed") } else { Ok(cell) },
                |retired, batch| {
                    assert_eq!(child(identity, 0), Some(old.borrowed()));
                    retired.extend(batch);
                    Err("release failed")
                },
                "publication failed",
            )
        };
        assert_eq!(result, Err("release failed"));
        assert_eq!(retired, [first]);

        retired.clear();
        // This test uses fabricated cell identities and does not install native activation hooks.
        let result = unsafe {
            crate::runtime_owner_frame::attach_object_children(
                identity, &[first, second], None, &mut retired,
                |_, cell| Ok(cell),
                |retired, batch| {
                    assert_eq!(child(identity, 0), Some(first.borrowed()));
                    assert_eq!(child(identity, 1), Some(second.borrowed()));
                    retired.extend(batch);
                    Ok(())
                },
                "publication failed",
            )
        };
        assert_eq!(result, Ok(()));
        assert_eq!(retired, [old]);
        assert_eq!(take(identity).expect("replacement owners").iter().collect::<Vec<_>>(), [first, second]);
    }

    /// Typed registry replacement keeps raw addresses internal and transfers each batch once.
    #[test]
    fn object_owner_registry_transfers_typed_batches() {
        let identity = 0x6f62_6a65_6374_0001;
        let _ = take(identity);
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);

        assert!(matches!(
            replace(identity, RuntimeOwnerBatch::new([first])),
            Ok(None)
        ));
        assert_eq!(child(identity, 0), Some(first.borrowed()));
        let displaced = match replace(identity, RuntimeOwnerBatch::new([second])) {
            Ok(Some(displaced)) => displaced,
            Ok(None) => panic!("replacement must displace the first owner batch"),
            Err(_) => panic!("registry lock must remain available"),
        };
        assert_eq!(displaced.iter().collect::<Vec<_>>(), [first]);
        assert_eq!(take(identity).expect("active owner batch").iter().collect::<Vec<_>>(), [second]);
    }
}

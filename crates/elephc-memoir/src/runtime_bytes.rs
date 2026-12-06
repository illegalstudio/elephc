//! Purpose:
//! Owns physical borrowing, copying, publication and writes for native runtime byte spans.
//!
//! Called from:
//! - Magician's FFI adapters, output-buffer queries, bytecode cache and native string bridges.
//!
//! Key details:
//! - An empty span may use a null pointer.
//! - A transferred pair is released by its own producer after the copy.
//! - Thread-local borrowed output keeps its allocation and pointer lifetime in one slot.

/// A borrowed view into a [`BorrowedBytesSlot`], valid until that slot is mutated or dropped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BorrowedBytesView {
    /// First byte of the current slot contents.
    pub pointer: *const u8,
    /// Number of readable bytes from [`Self::pointer`].
    pub length: usize,
}

/// Copyable identity of a borrowed byte slice whose owner is held by an external guard.
#[derive(Clone, Copy)]
pub struct BorrowedBytesKey {
    pointer: *const u8,
    length: usize,
}

impl BorrowedBytesKey {
    /// Captures a byte slice without extending its lifetime.
    pub fn new(bytes: &[u8]) -> Self {
        Self { pointer: bytes.as_ptr(), length: bytes.len() }
    }

    /// Copies the captured bytes when their length is within `maximum`.
    ///
    /// # Safety
    /// The original slice passed to [`Self::new`] must remain readable until the copy completes.
    #[allow(unsafe_code)]
    pub unsafe fn copy_if_within(self, maximum: usize) -> Option<Vec<u8>> {
        if self.length > maximum {
            return None;
        }
        unsafe { copy_borrowed(self.pointer, self.length) }
    }
}

/// Reusable storage for one borrowed byte result whose caller immediately copies it.
#[derive(Default)]
pub struct BorrowedBytesSlot(Vec<u8>);

impl BorrowedBytesSlot {
    /// Creates an empty slot without allocating storage.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Replaces the current contents and returns their borrowed pointer-length view.
    pub fn replace(&mut self, bytes: &[u8]) -> BorrowedBytesView {
        self.0.clear();
        self.0.extend_from_slice(bytes);
        BorrowedBytesView {
            pointer: self.0.as_ptr(),
            length: self.0.len(),
        }
    }
}

/// Borrows a native byte span after checking its ABI length and null sentinel.
///
/// # Safety
/// A non-null pointer with a valid nonzero length must be readable for that many bytes, and
/// the returned slice must not outlive that storage or any operation that invalidates it.
#[allow(unsafe_code)]
pub unsafe fn borrow<'a>(
    pointer: *const u8,
    length: impl TryInto<usize>,
) -> Option<&'a [u8]> {
    let length = length.try_into().ok()?;
    if length == 0 {
        return Some(&[]);
    }
    if pointer.is_null() || length > isize::MAX as usize {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(pointer, length) })
}

/// Copies bytes into caller-owned writable storage.
///
/// Returns `false` when a nonempty write has a null destination or an unsupported length.
///
/// # Safety
/// A non-null destination must be writable for `bytes.len()` bytes and must not overlap `bytes`.
#[allow(unsafe_code)]
pub unsafe fn write(destination: *mut u8, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if destination.is_null() || bytes.len() > isize::MAX as usize {
        return false;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len()) };
    true
}

/// Copies a borrowed native span after checking the ABI length and null sentinel.
///
/// # Safety
/// A non-null pointer with a valid nonzero length must be readable for that many bytes.
#[allow(unsafe_code)]
pub unsafe fn copy_borrowed(pointer: *const u8, length: impl TryInto<usize>) -> Option<Vec<u8>> {
    unsafe { borrow(pointer, length) }.map(<[u8]>::to_vec)
}

/// Copies a transferred native span and returns its ownership to the producing allocator.
///
/// # Safety
/// The pointer and length must satisfy the borrowed contract when valid. The release callback
/// must accept this pointer even for empty spans and rejected lengths.
#[allow(unsafe_code)]
pub unsafe fn copy_owned(
    pointer: *const u8,
    length: impl TryInto<usize>,
    release: impl FnOnce(*const u8),
) -> Option<Vec<u8>> {
    let bytes = unsafe { copy_borrowed(pointer, length) };
    release(pointer);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original allocator receives a transferred pointer even when its length is rejected.
    #[test]
    #[allow(unsafe_code)]
    fn owned_bytes_release_survives_rejected_lengths() {
        let bytes = [1u8, 2, 3];
        let pointer = bytes.as_ptr();
        let mut released = None;
        let copied = unsafe { copy_owned(pointer, -1i64, |pointer| released = Some(pointer)) };
        assert!(copied.is_none());
        assert_eq!(released, Some(pointer));
    }

    /// Replacing borrowed output updates both bytes and the published view together.
    #[test]
    fn borrowed_slot_replaces_contents_and_view() {
        let mut slot = BorrowedBytesSlot::new();
        let first = slot.replace(b"first");
        assert_eq!(first.length, 5);
        assert_eq!(slot.0, b"first");
        let second = slot.replace(b"next");
        assert_eq!(second.length, 4);
        assert_eq!(slot.0, b"next");
    }

    /// A guarded key copies its live source and rejects an over-limit request.
    #[test]
    #[allow(unsafe_code)]
    fn borrowed_key_copies_only_within_limit() {
        let bytes = b"cache key";
        let key = BorrowedBytesKey::new(bytes);
        assert_eq!(unsafe { key.copy_if_within(bytes.len()) }, Some(bytes.to_vec()));
        assert_eq!(unsafe { key.copy_if_within(bytes.len() - 1) }, None);
    }

    /// A valid destination receives every byte while a null destination fails closed.
    #[test]
    #[allow(unsafe_code)]
    fn byte_write_validates_and_copies_destination() {
        let mut destination = [0u8; 4];
        assert!(unsafe { write(destination.as_mut_ptr(), b"memo") });
        assert_eq!(&destination, b"memo");
        assert!(!unsafe { write(std::ptr::null_mut(), b"x") });
        assert!(unsafe { write(std::ptr::null_mut(), b"") });
    }
}

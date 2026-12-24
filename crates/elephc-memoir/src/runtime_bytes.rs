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

use std::cell::Cell;
use std::ffi::{CStr, c_char};

/// A borrowed view into a [`BorrowedBytesSlot`], valid until that slot is mutated or dropped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BorrowedBytesView {
    /// First byte of the current slot contents.
    pub pointer: *const u8,
    /// Number of readable bytes from [`Self::pointer`].
    pub length: usize,
}

/// Copyable address and length of a slice held by an active scope.
#[derive(Clone, Copy)]
struct BorrowedBytesKey {
    pointer: *const u8,
    length: usize,
}

/// Publishes borrowed source bytes for the duration of a synchronous, possibly nested call.
#[derive(Default)]
pub struct ScopedBorrowedBytes(Cell<Option<BorrowedBytesKey>>);

impl ScopedBorrowedBytes {
    /// Creates an empty scoped slot.
    pub const fn new() -> Self {
        Self(Cell::new(None))
    }

    /// Installs the source while running the callback and restores the previous source on unwind.
    pub fn with_source<T>(&self, bytes: &[u8], body: impl FnOnce() -> T) -> T {
        let previous = self.0.replace(Some(BorrowedBytesKey {
            pointer: bytes.as_ptr(),
            length: bytes.len(),
        }));
        let _restore = RestoreBorrowedBytes { slot: &self.0, previous };
        body()
    }

    /// Copies the active source when its length is within the caller's limit.
    #[allow(unsafe_code)]
    pub fn copy_if_within(&self, maximum: usize) -> Option<Vec<u8>> {
        let key = self.0.get()?;
        if key.length > maximum {
            return None;
        }
        // Only with_source installs a key. Its slice remains borrowed until its guard restores
        // the prior key, and neither the raw pointer nor the guard can escape through this API.
        unsafe { copy_borrowed(key.pointer, key.length) }
    }
}

/// Restores the outer source before the inner call's borrow can expire.
struct RestoreBorrowedBytes<'a> {
    slot: &'a Cell<Option<BorrowedBytesKey>>,
    previous: Option<BorrowedBytesKey>,
}

impl Drop for RestoreBorrowedBytes<'_> {
    /// Restores the previous pointer and length on all exit paths.
    fn drop(&mut self) {
        self.slot.set(self.previous);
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
    unsafe { crate::runtime_pointer::borrow_slice(pointer, length.try_into().ok()?) }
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

/// Copies a borrowed NUL-terminated native string without taking ownership of its storage.
///
/// # Safety
/// A non-null pointer must satisfy the contract of [`CStr::from_ptr`] for the duration of the copy.
#[allow(unsafe_code)]
#[inline]
pub unsafe fn copy_c_string(pointer: *const c_char) -> Option<Vec<u8>> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_bytes().to_vec())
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

/// Copies output from a native writer that reports its size before filling a caller buffer.
/// The null probe can report a nonzero size with a false status. Only a successful fill publishes
/// bytes, and its reported count cannot extend the initialized allocation.
pub fn copy_sized_output(mut fill: impl FnMut(*mut u8, usize, &mut usize) -> bool) -> Vec<u8> {
    let mut capacity = 0;
    fill(std::ptr::null_mut(), 0, &mut capacity);
    if capacity == 0 {
        return Vec::new();
    }
    let mut bytes = vec![0; capacity];
    let mut written = 0;
    if !fill(bytes.as_mut_ptr(), capacity, &mut written) {
        return Vec::new();
    }
    bytes.truncate(written.min(capacity));
    bytes
}

/// Writable ABI slots for a borrowed byte range. Empty until publication succeeds.
pub struct BorrowedBytesOut<'a> {
    pointer: &'a mut *const u8,
    length: &'a mut u64,
}

impl<'a> BorrowedBytesOut<'a> {
    /// Clears both outputs together after checking that neither slot is missing.
    ///
    /// # Safety
    /// The two non-null addresses must be aligned, disjoint and exclusively writable for 'a.
    #[allow(unsafe_code)]
    pub unsafe fn prepare(pointer: *mut *const u8, length: *mut u64) -> Option<Self> {
        if pointer.is_null() || length.is_null() {
            return None;
        }
        let output = Self { pointer: unsafe { &mut *pointer }, length: unsafe { &mut *length } };
        *output.pointer = std::ptr::null();
        *output.length = 0;
        Some(output)
    }

    /// Publishes a caller-managed range without extending the lifetime of the bytes.
    pub fn publish(self, pointer: *const u8, length: u64) {
        *self.pointer = pointer;
        *self.length = length;
    }
}

#[cfg(test)]
mod tests {
    /// An absent slot leaves its peer untouched, a valid pair starts empty.
    #[test]
    #[allow(unsafe_code)]
    fn borrowed_bytes_output_requires_both_slots() {
        let bytes = b"name";
        let mut pointer = bytes.as_ptr();
        let mut length = 9;
        unsafe {
            assert!(super::BorrowedBytesOut::prepare(&mut pointer, std::ptr::null_mut()).is_none());
            assert!(super::BorrowedBytesOut::prepare(std::ptr::null_mut(), &mut length).is_none());
            assert_eq!((pointer, length), (bytes.as_ptr(), 9));
            super::BorrowedBytesOut::prepare(&mut pointer, &mut length).unwrap();
            assert!(pointer.is_null());
            assert_eq!(length, 0);
            super::BorrowedBytesOut::prepare(&mut pointer, &mut length).unwrap().publish(bytes.as_ptr(), 4);
        }
        assert_eq!((pointer, length), (bytes.as_ptr(), 4));
    }

    use super::*;

    /// Null and empty strings stay distinct and the result owns the original non-UTF-8 bytes.
    #[test]
    #[allow(unsafe_code)]
    fn c_string_copy_preserves_raw_bytes_and_distinguishes_null() {
        let mut bytes = [0xffu8, b'x', 0, b'y'];
        let copied = unsafe { copy_c_string(bytes.as_ptr().cast()) };
        bytes.fill(0);
        assert_eq!(copied, Some(vec![0xff, b'x']));
        assert_eq!(unsafe { copy_c_string(bytes.as_ptr().cast()) }, Some(vec![]));
        assert_eq!(unsafe { copy_c_string(std::ptr::null()) }, None);
    }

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

    /// The null probe can fail with a capacity, and only a successful fill publishes bytes.
    #[test]
    #[allow(unsafe_code)]
    fn sized_output_honors_the_probe_and_bounds_the_published_bytes() {
        for (status, reported, expected) in [(true, 1, &b"m"[..]), (true, 9, &b"me"[..]), (false, 2, &b""[..])] {
            let mut calls = 0;
            let bytes = copy_sized_output(|pointer, capacity, length| {
                calls += 1;
                if pointer.is_null() {
                    assert_eq!(capacity, 0);
                    *length = 2;
                    return false;
                }
                assert_eq!(capacity, 2);
                assert!(unsafe { write(pointer, b"me") });
                *length = reported;
                status
            });
            assert_eq!(calls, 2);
            assert_eq!(bytes, expected);
        }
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

    /// Scoped sources distinguish empty from absent and restore nested sources even after panic.
    #[test]
    fn scoped_borrow_restores_nested_source_and_enforces_limit() {
        let slot = ScopedBorrowedBytes::new();
        assert_eq!(slot.copy_if_within(5), None);
        slot.with_source(b"outer", || {
            assert_eq!(slot.copy_if_within(5), Some(b"outer".to_vec()));
            assert_eq!(slot.copy_if_within(4), None);
            slot.with_source(b"", || assert_eq!(slot.copy_if_within(0), Some(Vec::new())));
            let thrown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let inner = b"inner".to_vec();
                slot.with_source(&inner, || {
                    assert_eq!(slot.copy_if_within(5), Some(b"inner".to_vec()));
                    panic!("test restoration");
                });
            }));
            assert!(thrown.is_err());
            assert_eq!(slot.copy_if_within(5), Some(b"outer".to_vec()));
        });
        assert_eq!(slot.copy_if_within(5), None);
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

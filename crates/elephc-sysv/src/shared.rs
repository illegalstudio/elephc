//! Purpose: store serialized PHP variables in System V shared memory.
//! Called from: the SysvSharedMemory prelude.
//! Key details: the PHP_SM header and chunk sizes match PHP's 64-bit ABI.
//! Callers synchronize concurrent access with a semaphore, as with ext/sysvshm.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::{cell::RefCell, collections::HashMap, ptr};

const HEADER: usize = 40;
const CHUNK: usize = 24;
const MAGIC: &[u8; 8] = b"PHP_SM\0\0";

struct Segment {
    id: i32,
    key: i32,
    base: *mut u8,
    size: usize,
}

impl Drop for Segment {
    /// Releases the process mapping, including on thread exit.
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.base.cast());
        }
    }
}

thread_local! {
    static SEGMENTS: RefCell<HashMap<i64, Segment>> = RefCell::new(HashMap::new());
}
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);

impl Segment {
    /// Reads an aligned word at a previously bounds-checked offset.
    fn word(&self, offset: usize) -> usize {
        unsafe { ptr::read_volatile(self.base.add(offset).cast()) }
    }

    /// Updates an aligned word at a previously bounds-checked offset.
    fn write(&self, offset: usize, value: usize) {
        unsafe { ptr::write_volatile(self.base.add(offset).cast(), value) }
    }

    /// Snapshots and bounds-checks the segment header and each visited chunk.
    fn locate(&self, key: i64) -> Option<(usize, usize, Option<(usize, usize, usize)>)> {
        let start = self.word(8);
        let end = self.word(16);
        let total = self.word(32);
        if start != HEADER || end < start || end % 8 != 0 || total < end || total > self.size {
            return None;
        }
        let mut pos = start;
        while pos < end {
            if end - pos < CHUNK {
                return None;
            }
            let len = self.word(pos + 8);
            let stride = self.word(pos + 16);
            if stride < CHUNK || stride % 8 != 0 || stride > end - pos || len > stride - CHUNK {
                return None;
            }
            if self.word(pos) == key as usize {
                return Some((end, total, Some((pos, stride, len))));
            }
            pos += stride;
        }
        Some((end, total, None))
    }

    /// Accesses a serialized variable after validating offsets against the actual mapping.
    unsafe fn access(&self, key: i64, operation: i64, data: *const u8, len: usize) -> i64 {
        let Some((end, total, slot)) = self.locate(key) else {
            return -1;
        };
        if operation == 0 {
            return i64::from(slot.is_some());
        }
        if operation == 1 {
            let Some((pos, _, length)) = slot else {
                return -1;
            };
            return super::OUTPUT.with_borrow_mut(|out| {
                out.clear();
                if out.try_reserve_exact(length).is_err() {
                    return -1;
                }
                ptr::copy_nonoverlapping(self.base.add(pos + CHUNK), out.as_mut_ptr(), length);
                out.set_len(length);
                length as i64
            });
        }
        if !matches!(operation, 2 | 3) || (operation == 2 && slot.is_none()) {
            return -1;
        }
        let (pos, old, _) = slot.unwrap_or((end, 0, 0));
        let next = end - old;
        let stride = if operation == 3 {
            let Some(n) = len.checked_add(39) else {
                return -1;
            };
            n & !7
        } else {
            0
        };
        if stride > total - next {
            return -1;
        }
        ptr::copy(
            self.base.add(pos + old),
            self.base.add(pos),
            end - pos - old,
        );
        if stride != 0 {
            self.write(next, key as usize);
            self.write(next + 8, len);
            self.write(next + 16, stride);
            ptr::copy_nonoverlapping(data, self.base.add(next + CHUNK), len);
        }
        self.write(16, next + stride);
        self.write(24, total - next - stride);
        0
    }
}

/// Attaches an existing segment or initializes a newly created PHP segment.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_attach(key: i64, size: i64, permissions: i64) -> i64 {
    if size <= 0 {
        return -1;
    }
    let mut created = false;
    let mut id = if key == 0 {
        -1
    } else {
        libc::shmget(key as _, 0, 0)
    };
    if id < 0 {
        id = libc::shmget(
            key as _,
            size as usize,
            libc::IPC_CREAT | libc::IPC_EXCL | (permissions as i32 & 0o777),
        );
        created = id >= 0;
        if id < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
            id = libc::shmget(key as _, 0, 0);
        }
    }
    if id < 0 {
        return -1;
    }
    let mut info: libc::shmid_ds = std::mem::zeroed();
    let mut base = (-1isize) as *mut libc::c_void;
    if libc::shmctl(id, libc::IPC_STAT, &mut info) == 0 && info.shm_segsz as usize >= HEADER {
        base = libc::shmat(id, ptr::null(), 0);
    }
    if base as isize == -1 {
        if created {
            libc::shmctl(id, libc::IPC_RMID, ptr::null_mut());
        }
        return -1;
    }
    let seg = Segment {
        id,
        key: key as i32,
        base: base.cast(),
        size: info.shm_segsz as usize,
    };
    // PHP recognizes the NUL-terminated magic, including on an independently created segment.
    let magic = &*seg.base.cast::<AtomicU64>();
    if magic.load(Ordering::Acquire).to_ne_bytes()[..7] != MAGIC[..7] {
        seg.write(8, HEADER);
        seg.write(16, HEADER);
        seg.write(24, seg.size - HEADER);
        seg.write(32, seg.size);
        magic.store(u64::from_ne_bytes(*MAGIC), Ordering::Release);
    }
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    SEGMENTS.with_borrow_mut(|segments| segments.insert(handle, seg));
    handle
}

/// Performs a checked variable operation through an opaque attachment handle.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_shm(
    handle: i64,
    key: i64,
    operation: i64,
    data: *const u8,
    len: i64,
) -> i64 {
    SEGMENTS.with_borrow(|segments| {
        segments
            .get(&handle)
            .map_or(-1, |seg| seg.access(key, operation, data, len as usize))
    })
}

/// Marks a segment for removal or detaches this handle.
#[no_mangle]
pub extern "C" fn elephc_sysv_shm_close(handle: i64, remove: i64) -> i64 {
    SEGMENTS.with_borrow_mut(|segments| {
        if remove == 0 {
            return if segments.remove(&handle).is_some() {
                0
            } else {
                -1
            };
        }
        let Some(seg) = segments.get(&handle) else { return -1 };
        if unsafe { libc::shmctl(seg.id, libc::IPC_RMID, ptr::null_mut()) } == 0 {
            return 0;
        }
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL);
        let reason = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) };
        let warning = format!("shm_remove(): Failed for key 0x{:x}, id {}: {}", seg.key as u32, seg.id, reason.to_string_lossy());
        let length = warning.len() as i64;
        super::OUTPUT.with_borrow_mut(|out| *out = warning.into_bytes());
        length
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attaching an uninitialized segment adopts its kernel-reported size and preserves later writes.
    #[test]
    fn sysv_segment_adopts_existing_storage() {
        unsafe {
            // Reserve a fresh key without opening or removing another process's segment.
            let mut key = libc::getpid();
            let id = loop {
                let id = libc::shmget(key, 4096, 0o600 | libc::IPC_CREAT | libc::IPC_EXCL);
                if id >= 0 { break id; }
                assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EEXIST));
                key += 1;
            };
            let first = elephc_sysv_attach(key.into(), 128, 0o600);
            let second = elephc_sysv_attach(key.into(), 128, 0o600);
            libc::shmctl(id, libc::IPC_RMID, ptr::null_mut());
            assert!(first > 0 && second > 0);
            let data = [1u8; 1000];
            assert_eq!(elephc_sysv_shm(first, 9, 3, data.as_ptr(), 1000), 0);
            assert_eq!(elephc_sysv_shm(second, 9, 1, ptr::null(), 0), 1000);
            assert_eq!(elephc_sysv_shm_close(first, 0), 0);
            assert_eq!(elephc_sysv_shm_close(second, 0), 0);
        }
    }

    /// A failed oversized replacement preserves the previous binary variable.
    #[test]
    fn sysv_segment_replacement_is_atomic_on_capacity_failure() {
        unsafe {
            let handle = elephc_sysv_attach(0, 256, 0o600);
            assert!(handle > 0);
            assert_eq!(elephc_sysv_shm_close(handle, 1), 0);
            assert_eq!(elephc_sysv_shm(handle, 9, 3, b"a\0b".as_ptr(), 3), 0);
            let capacity = SEGMENTS.with_borrow(|segments| segments[&handle].size);
            let oversized = vec![0; capacity];
            assert_eq!(elephc_sysv_shm(handle, 9, 3, oversized.as_ptr(), capacity as i64), -1);
            assert_eq!(elephc_sysv_shm(handle, 9, 1, ptr::null(), 0), 3);
            crate::OUTPUT.with_borrow(|out| assert_eq!(out, b"a\0b"));
            assert_eq!(elephc_sysv_shm_close(handle, 0), 0);
            assert_eq!(elephc_sysv_shm(handle, 9, 0, ptr::null(), 0), -1);
        }
    }
}

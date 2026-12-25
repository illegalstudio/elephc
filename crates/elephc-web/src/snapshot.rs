//! Purpose:
//! Shared store behind `Elephc\Web\SnapshotStore`: named byte strings that one process
//! replaces as a whole and every process of the server reads.
//!
//! Called from:
//! - The `--web` runtime-contract prelude, through the `elephc_web_snapshot_*` C symbols.
//! - `crate::background`, which reserves the store when a background worker is registered.
//!
//! Key details:
//! - The master reserves the store before it forks, so every process inherits the same
//!   header mapping and the same unlinked data file.
//! - Each name owns two regions of that file. A publication writes the region readers are not
//!   using, then moves the generation, so a writer killed halfway leaves the previous
//!   version readable.
//! - Readers take no lock. They copy a region and drop the copy when a later publication may
//!   have started to overwrite it.
//! - Every buffer here is as large as a snapshot, so it counts toward the `memory_limit` of
//!   the program. Charging may not return: no `RefCell` is borrowed at that point.
//! - The write claim is a POSIX record lock: the kernel releases it when its process dies.

use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use elephc_memory_contract::{charged_zeroed, Charged};

/// Distinct snapshot names one server can hold.
const MAX_SNAPSHOTS: usize = 64;
/// Longest accepted name, in bytes. The PHP adapter checks the same limit.
const MAX_NAME: usize = 128;
/// Largest encoded snapshot. Regions are this far apart in a sparse file.
const REGION_BYTES: u64 = 1 << 30;
/// Offset of the lock bytes, past every data region. They are never written.
const LOCK_BASE: u64 = REGION_BYTES * 2 * MAX_SNAPSHOTS as u64;
/// Copies a reader discards before it reports that the writer never leaves it time to finish.
const MAX_READ_ATTEMPTS: u32 = 100;

/// Shared state of one name. All-zero is a free slot.
#[repr(C)]
struct Slot {
    /// 1 once `name` is complete.
    used: AtomicU32,
    name_len: AtomicU32,
    /// Written once, under the allocation lock, before `used`.
    name: std::cell::UnsafeCell<[u8; MAX_NAME]>,
    /// Last complete publication; 0 before the first. Its parity selects the region.
    generation: AtomicU64,
    /// Publication whose region was last opened for writing.
    writing: AtomicU64,
    lengths: [AtomicU64; 2],
}

/// Bytes that count toward `memory_limit` until they are dropped.
type Buffer = Charged<Vec<u8>>;

/// Why a publication or a read did not happen.
#[derive(Debug)]
enum StoreError {
    /// Another live process publishes this name.
    Claimed,
    /// Every slot already holds another name.
    Full,
    /// The encoded value exceeds one region.
    TooLarge,
    /// The operating system refused the operation.
    Io,
}

/// The mapped header and the data file, both inherited across `fork()`.
struct Store {
    header: *const [Slot; MAX_SNAPSHOTS],
    data: OwnedFd,
}

impl Store {
    /// Maps an empty header and creates the anonymous data file.
    fn create() -> io::Result<Self> {
        let data = anonymous_file()?;
        // SAFETY: a fresh shared anonymous mapping; the kernel fills it with zeroes, which is
        // the valid empty state of every slot.
        let header = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                std::mem::size_of::<[Slot; MAX_SNAPSHOTS]>(),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if header == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { header: header.cast(), data })
    }

    /// Returns the shared slot table.
    fn slots(&self) -> &[Slot; MAX_SNAPSHOTS] {
        // SAFETY: the mapping lives as long as the store and is only reached through atomics,
        // except `name`, which is immutable once `used` is set.
        unsafe { &*self.header }
    }

    /// Finds the slot of a published or reserved name.
    fn find(&self, name: &[u8]) -> Option<usize> {
        for (index, slot) in self.slots().iter().enumerate() {
            if slot.used.load(Ordering::SeqCst) == 0 {
                return None;
            }
            let len = slot.name_len.load(Ordering::SeqCst) as usize;
            // SAFETY: `used` was observed set, so the name is complete and no longer changes.
            if unsafe { &(&*slot.name.get())[..len] } == name {
                return Some(index);
            }
        }
        None
    }

    /// Finds the slot of `name`, reserving a free one under the allocation lock.
    fn find_or_reserve(&self, name: &[u8]) -> Result<usize, StoreError> {
        if let Some(index) = self.find(name) {
            return Ok(index);
        }
        let allocation = LOCK_BASE + MAX_SNAPSHOTS as u64;
        self.lock(allocation, libc::F_WRLCK, true).map_err(|_| StoreError::Io)?;
        let reserved = self.reserve_locked(name);
        let _ = self.lock(allocation, libc::F_UNLCK, true);
        reserved
    }

    /// Reserves a slot for `name`. The caller holds the allocation lock.
    fn reserve_locked(&self, name: &[u8]) -> Result<usize, StoreError> {
        if let Some(index) = self.find(name) {
            return Ok(index);
        }
        let index = self
            .slots()
            .iter()
            .position(|slot| slot.used.load(Ordering::SeqCst) == 0)
            .ok_or(StoreError::Full)?;
        let slot = &self.slots()[index];
        // SAFETY: the slot is free and the allocation lock excludes every other writer;
        // readers ignore the name until `used` is set below.
        unsafe { (&mut *slot.name.get())[..name.len()].copy_from_slice(name) };
        slot.name_len.store(name.len() as u32, Ordering::SeqCst);
        slot.used.store(1, Ordering::SeqCst);
        Ok(index)
    }

    /// Takes or releases the record lock on one lock byte.
    fn lock(&self, offset: u64, kind: impl Into<libc::c_int>, wait: bool) -> io::Result<()> {
        // SAFETY: `flock` is plain data; every field used by `fcntl` is set below.
        let mut request: libc::flock = unsafe { std::mem::zeroed() };
        request.l_type = kind.into() as _;
        request.l_whence = libc::SEEK_SET as _;
        request.l_start = offset as _;
        request.l_len = 1;
        let command = if wait { libc::F_SETLKW } else { libc::F_SETLK };
        loop {
            // SAFETY: the descriptor is owned by `self` and `request` outlives the call.
            if unsafe { libc::fcntl(self.data.as_raw_fd(), command, &request) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    /// Returns the last complete generation of `name`, 0 when nothing was published.
    fn generation(&self, name: &[u8]) -> u64 {
        self.find(name)
            .map_or(0, |index| self.slots()[index].generation.load(Ordering::SeqCst))
    }

    /// Replaces the snapshot of `name`. Returns false when the bytes are already current.
    ///
    /// `claim` makes this process the only one allowed to publish `name` until it exits.
    fn publish(&self, name: &[u8], bytes: &[u8], claim: bool) -> Result<bool, StoreError> {
        if bytes.len() as u64 > REGION_BYTES {
            return Err(StoreError::TooLarge);
        }
        let index = self.find_or_reserve(name)?;
        if claim {
            self.lock(LOCK_BASE + index as u64, libc::F_WRLCK, false)
                .map_err(|error| match error.raw_os_error() {
                    Some(libc::EACCES | libc::EAGAIN) => StoreError::Claimed,
                    _ => StoreError::Io,
                })?;
        }
        let slot = &self.slots()[index];
        let current = slot.generation.load(Ordering::SeqCst);
        if current > 0
            && slot.lengths[(current & 1) as usize].load(Ordering::SeqCst) == bytes.len() as u64
        {
            let mut previous = charged_zeroed(bytes.len()).ok_or(StoreError::Io)?;
            self.read_region(index, current, &mut previous).map_err(|_| StoreError::Io)?;
            if *previous == bytes {
                return Ok(false);
            }
        }
        let next = current + 1;
        // Readers still copying generation `next - 2` see this before their bytes change.
        slot.writing.store(next, Ordering::SeqCst);
        self.write_region(index, next, bytes).map_err(|_| StoreError::Io)?;
        slot.lengths[(next & 1) as usize].store(bytes.len() as u64, Ordering::SeqCst);
        slot.generation.store(next, Ordering::SeqCst);
        Ok(true)
    }

    /// Copies the last complete publication of `name` with its generation.
    fn read(&self, name: &[u8]) -> Result<Option<(u64, Buffer)>, StoreError> {
        let Some(index) = self.find(name) else { return Ok(None) };
        let slot = &self.slots()[index];
        for attempt in 0..MAX_READ_ATTEMPTS {
            let generation = slot.generation.load(Ordering::SeqCst);
            if generation == 0 {
                return Ok(None);
            }
            let length = slot.lengths[(generation & 1) as usize].load(Ordering::SeqCst);
            let mut bytes = charged_zeroed(length as usize).ok_or(StoreError::Io)?;
            let copied = self.read_region(index, generation, &mut bytes);
            // This region is reused by generation + 2. If that publication had not started
            // by now, nothing touched the bytes or the length while they were copied.
            if slot.writing.load(Ordering::SeqCst) < generation + 2 {
                return copied.map(|()| Some((generation, bytes))).map_err(|_| StoreError::Io);
            }
            if attempt > 2 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Err(StoreError::Io)
    }

    /// Fills `bytes` from the region of one generation.
    fn read_region(&self, index: usize, generation: u64, bytes: &mut [u8]) -> io::Result<()> {
        let base = region_offset(index, generation);
        let mut done = 0;
        while done < bytes.len() {
            let rest = &mut bytes[done..];
            // SAFETY: `rest` is a live writable buffer of the given length.
            let count = unsafe {
                libc::pread(
                    self.data.as_raw_fd(),
                    rest.as_mut_ptr().cast(),
                    rest.len(),
                    (base + done as u64) as libc::off_t,
                )
            };
            done += transferred(count)?;
        }
        Ok(())
    }

    /// Writes `bytes` into the region of one generation.
    fn write_region(&self, index: usize, generation: u64, bytes: &[u8]) -> io::Result<()> {
        let base = region_offset(index, generation);
        let mut done = 0;
        while done < bytes.len() {
            let rest = &bytes[done..];
            // SAFETY: `rest` is a live readable buffer of the given length.
            let count = unsafe {
                libc::pwrite(
                    self.data.as_raw_fd(),
                    rest.as_ptr().cast(),
                    rest.len(),
                    (base + done as u64) as libc::off_t,
                )
            };
            done += transferred(count)?;
        }
        Ok(())
    }
}

/// Converts a `pread`/`pwrite` result into progress: 0 after a signal, an error when the file
/// ends early or the call fails.
fn transferred(count: libc::ssize_t) -> io::Result<usize> {
    match count {
        0 => Err(io::ErrorKind::UnexpectedEof.into()),
        count if count > 0 => Ok(count as usize),
        _ => {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted { Ok(0) } else { Err(error) }
        }
    }
}

/// Returns where one generation of one slot is stored in the data file.
fn region_offset(index: usize, generation: u64) -> u64 {
    (index as u64 * 2 + (generation & 1)) * REGION_BYTES
}

/// Creates the data file in memory. The kernel frees it with its last descriptor.
#[cfg(target_os = "linux")]
fn anonymous_file() -> io::Result<OwnedFd> {
    // The raw system call keeps the archive linkable against C libraries without the wrapper.
    // SAFETY: the name is a valid C string and the result is checked before it is owned.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            c"elephc-web-snapshots".as_ptr(),
            libc::MFD_CLOEXEC as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

/// Creates the data file in the temporary directory and unlinks it at once: only inherited
/// descriptors reach it, and the kernel frees it with the last one.
#[cfg(not(target_os = "linux"))]
fn anonymous_file() -> io::Result<OwnedFd> {
    use std::os::unix::ffi::OsStrExt;

    let mut template = std::env::temp_dir()
        .join("elephc-web-snapshots.XXXXXX")
        .as_os_str()
        .as_bytes()
        .to_vec();
    template.push(0);
    // SAFETY: `template` is a writable NUL-terminated buffer; `mkstemp` creates the file with
    // mode 0600 and the descriptor is checked before it is owned.
    let file = unsafe {
        let fd = libc::mkstemp(template.as_mut_ptr().cast());
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        libc::unlink(template.as_ptr().cast());
        OwnedFd::from_raw_fd(fd)
    };
    // SAFETY: sets a flag on a descriptor this function owns.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// The server's store, or null while nothing reserved it. Never freed.
static STORE: AtomicPtr<Store> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    /// Bytes in transit between PHP strings and the store.
    static TRANSFER: RefCell<Option<Buffer>> = const { RefCell::new(None) };
}

/// Returns the reserved store.
fn store() -> Option<&'static Store> {
    // SAFETY: only `reserve` stores here, a leaked allocation.
    unsafe { STORE.load(Ordering::SeqCst).as_ref() }
}

/// Creates the store unless it exists. Only the master may call this, before it forks.
pub(crate) fn reserve() -> io::Result<()> {
    if store().is_none() {
        STORE.store(Box::into_raw(Box::new(Store::create()?)), Ordering::SeqCst);
    }
    Ok(())
}

/// Borrows a snapshot name the PHP adapter already validated.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string.
unsafe fn name_bytes<'a>(name: *const c_char) -> &'a [u8] {
    let bytes = CStr::from_ptr(name).to_bytes();
    &bytes[..bytes.len().min(MAX_NAME)]
}

/// Returns the last complete version of `name`, 0 when nobody published it.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_snapshot_version(name: *const c_char) -> i64 {
    store().map_or(0, |store| store.generation(name_bytes(name)) as i64)
}

/// Sizes the transfer buffer for an encoded snapshot and returns where PHP writes it, or null
/// when the system has no memory left. Past `memory_limit` this ends in PHP's fatal error.
#[no_mangle]
pub extern "C" fn elephc_web_snapshot_stage(len: i64) -> *mut u8 {
    TRANSFER.take();
    let mut buffer = charged_zeroed(len.max(0) as usize);
    let start = buffer.as_mut().map_or(std::ptr::null_mut(), |bytes| bytes.as_mut_ptr());
    TRANSFER.set(buffer);
    start
}

/// Publishes the staged bytes under `name` and empties the transfer buffer.
///
/// Returns 1 for a new version, 0 when the bytes are already current, -1 when the server
/// reserved no store, -2 when another process publishes this name, -3 when every name is
/// taken, -4 when the value is too large, and -5 on an operating-system error.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_snapshot_publish(name: *const c_char) -> i64 {
    let Some(bytes) = TRANSFER.take() else { return -5 };
    // The preload runs in the master, which publishes initial values without keeping the
    // name: the worker that takes over could otherwise never publish it.
    let serving = crate::background::server_started();
    if !serving && reserve().is_err() {
        return -5;
    }
    let Some(store) = store() else { return -1 };
    match store.publish(name_bytes(name), &bytes, serving) {
        Ok(changed) => i64::from(changed),
        Err(StoreError::Claimed) => -2,
        Err(StoreError::Full) => -3,
        Err(StoreError::TooLarge) => -4,
        Err(StoreError::Io) => -5,
    }
}

/// Copies the last complete version of `name` into the transfer buffer and returns that
/// version, 0 when nobody published it, or -5 on an operating-system error.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_snapshot_load(name: *const c_char) -> i64 {
    match store().map_or(Ok(None), |store| store.read(name_bytes(name))) {
        Ok(Some((version, bytes))) => {
            TRANSFER.set(Some(bytes));
            version as i64
        }
        Ok(None) => 0,
        Err(_) => -5,
    }
}

/// Returns the bytes of the last load, valid until the next snapshot call.
#[no_mangle]
pub extern "C" fn elephc_web_snapshot_ptr() -> *const u8 {
    TRANSFER.with_borrow(|buffer| buffer.as_ref().map_or(std::ptr::null(), |bytes| bytes.as_ptr()))
}

/// Returns the length of the last load.
#[no_mangle]
pub extern "C" fn elephc_web_snapshot_len() -> i64 {
    TRANSFER.with_borrow(|buffer| buffer.as_ref().map_or(0, |bytes| bytes.len() as i64))
}

/// Frees the transfer buffer once PHP holds its own copy.
#[no_mangle]
pub extern "C" fn elephc_web_snapshot_release() {
    TRANSFER.take();
}

#[cfg(test)]
mod tests {
    use super::*;
    use elephc_memory_contract::fake;

    /// Reads the current version of a published name.
    fn current(store: &Store, name: &[u8]) -> (u64, Vec<u8>) {
        let (version, bytes) = store.read(name).unwrap().expect("published");
        (version, bytes.to_vec())
    }

    /// Staged, compared and loaded bytes count toward the memory limit while they are held.
    #[test]
    fn buffers_count_toward_the_memory_limit() {
        fake::reset();
        assert!(!elephc_web_snapshot_stage(1_000).is_null());
        assert_eq!(fake::live(), 1_000);
        elephc_web_snapshot_release();
        assert_eq!(fake::live(), 0);

        let store = Store::create().unwrap();
        store.publish(b"config", &[1; 600], true).unwrap();
        let (_, held) = store.read(b"config").unwrap().unwrap();
        assert_eq!(fake::live(), 600);
        fake::set_limit(1_000);
        assert!(store.read(b"config").is_err());
        assert!(store.publish(b"config", &[2; 600], true).is_err());
        assert!(elephc_web_snapshot_stage(600).is_null());
        assert_eq!(fake::refused(), 3);
        drop(held);
        assert!(store.publish(b"config", &[2; 600], true).unwrap());
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// Forks `body` and returns its pid; the child exits 0 when `body` returns true.
    fn fork(body: impl FnOnce() -> bool) -> libc::pid_t {
        // SAFETY: the child only runs `body` and leaves through `_exit`.
        match unsafe { libc::fork() } {
            0 => {
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
                unsafe { libc::_exit(if matches!(ok, Ok(true)) { 0 } else { 1 }) }
            }
            pid => pid,
        }
    }

    /// Reaps `pid` and returns whether it exited 0.
    fn succeeded(pid: libc::pid_t) -> bool {
        let mut status = 0;
        // SAFETY: `pid` is a direct child this test forked.
        unsafe { libc::waitpid(pid, &mut status, 0) == pid && status == 0 }
    }

    /// A publication replaces the whole value, and publishing the same bytes keeps the version.
    #[test]
    fn an_identical_publication_keeps_the_version() {
        let store = Store::create().unwrap();
        assert!(store.read(b"config").unwrap().is_none());
        assert!(store.publish(b"config", b"one", true).unwrap());
        assert!(!store.publish(b"config", b"one", true).unwrap());
        assert_eq!(current(&store, b"config"), (1, b"one".to_vec()));
        assert!(store.publish(b"config", b"longer", true).unwrap());
        assert!(store.publish(b"config", b"", true).unwrap());
        assert_eq!(current(&store, b"config"), (3, Vec::new()));
        assert_eq!(store.generation(b"other"), 0);
    }

    /// The table refuses one name too many and keeps serving the others.
    #[test]
    fn a_full_table_refuses_new_names() {
        let store = Store::create().unwrap();
        for index in 0..MAX_SNAPSHOTS {
            assert!(store.publish(format!("n{index}").as_bytes(), b"v", true).unwrap());
        }
        assert!(matches!(store.publish(b"extra", b"v", true), Err(StoreError::Full)));
        assert!(store.publish(b"n0", b"w", true).unwrap());
    }

    /// Readers in other processes never see bytes of two publications while one process
    /// replaces a value of changing length as fast as it can.
    #[test]
    fn concurrent_readers_never_mix_two_versions() {
        let store = Store::create().unwrap();
        let value = |n: u64| vec![(n % 251) as u8; 40_000 + (n % 7) as usize * 9_000];
        store.publish(b"config", &value(1), false).unwrap();
        let writer = fork(|| {
            (2..4_000).all(|n| matches!(store.publish(b"config", &value(n), true), Ok(true)))
        });
        let readers: Vec<_> = (0..3)
            .map(|_| {
                fork(|| {
                    let mut last = 0;
                    while last < 3_999 {
                        let Ok(Some((version, bytes))) = store.read(b"config") else { return false };
                        if version < last || *bytes != value(version) {
                            return false;
                        }
                        last = version;
                    }
                    true
                })
            })
            .collect();
        assert!(succeeded(writer));
        assert!(readers.into_iter().all(succeeded));
    }

    /// One live process publishes a name; its death frees the name, and a publication it left
    /// unfinished never becomes visible.
    #[test]
    fn a_dead_writer_frees_its_name_and_leaves_the_last_version() {
        let store = Store::create().unwrap();
        let mut ready = [0; 2];
        assert_eq!(unsafe { libc::pipe(ready.as_mut_ptr()) }, 0);
        let writer = fork(|| {
            store.publish(b"config", b"first", true).unwrap();
            // Stop halfway through the second publication.
            let slot = &store.slots()[0];
            slot.writing.store(2, Ordering::SeqCst);
            store.write_region(0, 2, b"half").unwrap();
            unsafe { libc::write(ready[1], b"r".as_ptr().cast(), 1) };
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        let mut byte = 0u8;
        assert_eq!(unsafe { libc::read(ready[0], (&mut byte as *mut u8).cast(), 1) }, 1);
        assert!(matches!(store.publish(b"config", b"mine", true), Err(StoreError::Claimed)));
        assert_eq!(current(&store, b"config"), (1, b"first".to_vec()));
        unsafe { libc::kill(writer, libc::SIGKILL) };
        assert!(!succeeded(writer));
        assert_eq!(current(&store, b"config"), (1, b"first".to_vec()));
        assert!(store.publish(b"config", b"mine", true).unwrap());
        assert_eq!(current(&store, b"config"), (2, b"mine".to_vec()));
        unsafe {
            libc::close(ready[0]);
            libc::close(ready[1]);
        }
    }
}

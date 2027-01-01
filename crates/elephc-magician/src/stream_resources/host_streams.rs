//! Purpose:
//! Gives eval code the streams the compiled program owns: `STDIN`, `STDOUT`, `STDERR` and any
//! stream compiled code opened, and opens the `php://` names of the process streams.
//!
//! Called from:
//! - `eval_stream_resource_id()` before a stream builtin uses its argument.
//! - `EvalStreamResources::open_path()` for `php://` names.
//!
//! Key details:
//! - The payload of such a resource is its descriptor. The entry borrows it: dropping the entry
//!   never closes the program's descriptor, and it is refreshed at every use because compiled
//!   code may have closed the stream and reused the number.
//! - The end-of-file flag lives in the runtime, so `feof()` agrees on both sides.

use std::io::{Seek, SeekFrom};

use elephc_memory_contract::Charge;

use super::*;

/// Runtime action clearing the end-of-file flag.
const CLEAR_EOF: u64 = 0;
/// Runtime action setting the end-of-file flag.
const SET_EOF: u64 = 1;
/// Runtime action answering the state bits.
const QUERY: u64 = 2;
/// Runtime action forgetting a descriptor about to be closed.
const RETIRE: u64 = 3;
/// State bit of a stream at end of file.
const AT_EOF: u64 = 1;
/// State bit of a descriptor whose bytes only the runtime can produce or consume.
const TRANSFORMED: u64 = 2;
/// First payload that is not a descriptor: userspace wrappers and phar writers start here.
const FIRST_SYNTHETIC_DESCRIPTOR: i64 = 0x4000_0000;

/// Returns whether a resource payload is a program descriptor whose bytes only the runtime
/// can produce or consume, so the compiled routine has to serve the call.
pub(crate) fn is_transformed_host_stream(payload: i64) -> bool {
    (0..FIRST_SYNTHETIC_DESCRIPTOR).contains(&payload)
        && crate::runtime_hooks::host_stream(payload as i32, QUERY) & TRANSFORMED != 0
}

/// Host file behind a stream entry, closed with the entry only when eval opened it.
pub(super) struct EvalHostFile {
    file: std::mem::ManuallyDrop<File>,
    borrowed: bool,
}

impl EvalHostFile {
    /// Takes ownership of a file eval opened.
    pub(super) fn owned(file: File) -> Self {
        Self { file: std::mem::ManuallyDrop::new(file), borrowed: false }
    }

    /// Borrows a descriptor the compiled program owns.
    fn borrowed(descriptor: i32) -> Self {
        let file = unsafe {
            // ManuallyDrop keeps this File from closing a descriptor eval does not own.
            File::from_raw_fd(descriptor)
        };
        Self { file: std::mem::ManuallyDrop::new(file), borrowed: true }
    }

    /// Publishes the end-of-file flag of a borrowed descriptor to the compiled program.
    pub(super) fn publish_eof(&self, eof: bool) {
        if self.borrowed {
            crate::runtime_hooks::host_stream(self.file.as_raw_fd(), if eof { SET_EOF } else { CLEAR_EOF });
        }
    }

    /// Closes a borrowed descriptor on behalf of `fclose()`; an owned one closes when dropped.
    pub(super) fn close(self) -> bool {
        if !self.borrowed {
            return true;
        }
        let descriptor = self.file.as_raw_fd();
        crate::runtime_hooks::host_stream(descriptor, RETIRE);
        let status = unsafe {
            // fclose() gives the program's descriptor up, so this is its last use.
            libc::close(descriptor)
        };
        status == 0
    }
}

impl std::ops::Deref for EvalHostFile {
    type Target = File;

    /// Borrows the underlying file.
    fn deref(&self) -> &File {
        &self.file
    }
}

impl std::ops::DerefMut for EvalHostFile {
    /// Mutably borrows the underlying file.
    fn deref_mut(&mut self) -> &mut File {
        &mut self.file
    }
}

impl Drop for EvalHostFile {
    /// Closes a file eval opened and leaves a borrowed descriptor open.
    fn drop(&mut self) {
        if !self.borrowed {
            unsafe {
                // The wrapper is being dropped, so the file is never used again.
                std::mem::ManuallyDrop::drop(&mut self.file);
            }
        }
    }
}

impl EvalStreamResources {
    /// Makes a stream of the compiled program usable by the stream builtins.
    ///
    /// Payloads of eval's own streams, synthetic descriptors and descriptors whose bytes the
    /// runtime transforms are left alone.
    pub(crate) fn adopt_host_stream(&mut self, payload: i64) {
        self.adopt_host_payload(payload, false);
    }

    /// Makes a program stream usable by the builtins that act on its descriptor alone, such as
    /// `flock()`: they need no bytes, so a transformed stream is taken too.
    pub(crate) fn adopt_host_descriptor(&mut self, payload: i64) {
        self.adopt_host_payload(payload, true);
    }

    /// Records one program descriptor, a transformed one only when `transformed` allows it.
    fn adopt_host_payload(&mut self, payload: i64, transformed: bool) {
        if !(0..FIRST_SYNTHETIC_DESCRIPTOR).contains(&payload) {
            return;
        }
        let descriptor = payload as i32;
        let state = crate::runtime_hooks::host_stream(descriptor, QUERY);
        let flags = unsafe {
            // F_GETFL only reads the status flags of the descriptor.
            libc::fcntl(descriptor, libc::F_GETFL)
        };
        if flags < 0 || (!transformed && state & TRANSFORMED != 0) {
            self.streams.remove(&payload);
            return;
        }
        let mode = match flags & libc::O_ACCMODE {
            _ if descriptor == libc::STDIN_FILENO => "rb",
            _ if descriptor <= libc::STDERR_FILENO => "wb",
            libc::O_RDONLY => "r",
            libc::O_WRONLY => "w",
            _ => "r+",
        };
        let uri = match descriptor {
            0 => "php://stdin",
            1 => "php://stdout",
            2 => "php://stderr",
            _ => "",
        };
        let mut stream = EvalFileStream::over(EvalHostFile::borrowed(descriptor), uri.to_string(), mode.to_string());
        stream.eof = state & AT_EOF != 0;
        self.streams.insert(payload, stream);
    }

    /// Opens a duplicate of the process descriptor a `php://` name stands for.
    pub(super) fn open_process_stream(&mut self, target: PhpProcessStream, path: &str, mode: &str) -> Option<i64> {
        let file = target.duplicate().ok()?;
        let mut stream = EvalFileStream::new(file, path.to_string(), mode.to_string());
        stream.program_output = matches!(target, PhpProcessStream::Output);
        Some(self.insert(stream))
    }

    /// Returns whether writes to a stream belong to the program's output (`php://output`),
    /// which goes through output buffering instead of a descriptor.
    pub(crate) fn writes_program_output(&self, id: i64) -> bool {
        self.streams.get(&id).is_some_and(|stream| stream.program_output)
    }
}

/// Process stream named by a `php://` URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhpProcessStream {
    /// `php://stdin`, `php://stdout`, `php://stderr` and `php://fd/N`.
    Descriptor(i32),
    /// `php://output`.
    Output,
}

impl PhpProcessStream {
    /// Duplicates the process descriptor into an independently owned file.
    fn duplicate(self) -> io::Result<File> {
        let descriptor = match self {
            Self::Descriptor(descriptor) => descriptor,
            Self::Output => libc::STDOUT_FILENO,
        };
        let duplicate = unsafe {
            // dup() returns a new descriptor nothing else owns.
            libc::dup(descriptor)
        };
        if duplicate < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe {
            // The duplicate was just created, so this File is its only owner.
            File::from_raw_fd(duplicate)
        })
    }

    /// Moves to an absolute position, or one counted from the end when negative.
    ///
    /// Fails for a pipe or a terminal, without consuming anything.
    pub(crate) fn seek(self, offset: i64) -> io::Result<()> {
        let from = match u64::try_from(offset) {
            Ok(position) => SeekFrom::Start(position),
            Err(_) => SeekFrom::End(offset),
        };
        self.duplicate()?.seek(from).map(|_| ())
    }

    /// Reads the process stream up to its end, or until `limit` bytes arrived, without waiting
    /// for more than that; `php://output` has none to give.
    ///
    /// The writer decides the size, so the growing buffer is charged against `memory_limit`
    /// until the returned charge is dropped.
    pub(crate) fn read(self, limit: Option<u64>) -> io::Result<(Vec<u8>, Charge)> {
        let out_of_memory = || io::Error::from(io::ErrorKind::OutOfMemory);
        let mut bytes = Vec::new();
        let mut charge = Charge::new(0).ok_or_else(out_of_memory)?;
        if self == Self::Output {
            return Ok((bytes, charge));
        }
        let mut source = self.duplicate()?.take(limit.unwrap_or(u64::MAX));
        let mut chunk = [0; 8192];
        loop {
            let read = match source.read(&mut chunk) {
                Ok(0) => return Ok((bytes, charge)),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if !charge.grow(read) {
                return Err(out_of_memory());
            }
            bytes.try_reserve(read).map_err(|_| out_of_memory())?;
            bytes.extend_from_slice(&chunk[..read]);
        }
    }
}

/// Returns the process stream a `php://` URL names; the scheme and name ignore case, as in PHP.
pub(crate) fn php_process_stream(path: &str) -> Option<PhpProcessStream> {
    let name = path.get(..6).filter(|scheme| scheme.eq_ignore_ascii_case("php://")).map(|_| &path[6..])?;
    let name = name.to_ascii_lowercase();
    Some(match name.as_str() {
        "stdin" => PhpProcessStream::Descriptor(libc::STDIN_FILENO),
        "stdout" => PhpProcessStream::Descriptor(libc::STDOUT_FILENO),
        "stderr" => PhpProcessStream::Descriptor(libc::STDERR_FILENO),
        "output" => PhpProcessStream::Output,
        _ => PhpProcessStream::Descriptor(name.strip_prefix("fd/")?.parse().ok().filter(|fd: &i32| *fd >= 0)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names map to descriptors without regard to case; anything else is not a process stream.
    #[test]
    fn php_names_map_to_process_streams() {
        assert_eq!(php_process_stream("php://stdin"), Some(PhpProcessStream::Descriptor(0)));
        assert_eq!(php_process_stream("PHP://StdErr"), Some(PhpProcessStream::Descriptor(2)));
        assert_eq!(php_process_stream("php://fd/7"), Some(PhpProcessStream::Descriptor(7)));
        assert_eq!(php_process_stream("php://output"), Some(PhpProcessStream::Output));
        for other in ["php://memory", "php://fd/x", "php://fd/-1", "php://nope", "stderr", "php:/", "é"] {
            assert_eq!(php_process_stream(other), None, "{other}");
        }
    }

    /// A bounded read returns as soon as it has its bytes, while the writer is still open.
    #[test]
    fn bounded_process_reads_do_not_wait_for_the_end() {
        let mut ends = [0; 2];
        assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
        assert_eq!(unsafe { libc::write(ends[1], b"ab".as_ptr().cast(), 2) }, 2);
        let (read, _charge) = PhpProcessStream::Descriptor(ends[0]).read(Some(1)).unwrap();
        assert_eq!(read, b"a");
        for end in ends {
            unsafe { libc::close(end) };
        }
    }

    /// A process read holds a charge for its bytes, and stops at `memory_limit`.
    #[test]
    fn process_reads_are_charged_against_the_memory_limit() {
        use elephc_memory_contract::fake;

        let mut ends = [0; 2];
        assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
        assert_eq!(unsafe { libc::write(ends[1], b"abcd".as_ptr().cast(), 4) }, 4);
        fake::reset();
        let (bytes, charge) = PhpProcessStream::Descriptor(ends[0]).read(Some(2)).unwrap();
        assert_eq!((bytes.as_slice(), fake::live()), (b"ab".as_slice(), 2));
        drop(charge);
        assert_eq!(fake::live(), 0);
        fake::set_limit(1);
        assert!(PhpProcessStream::Descriptor(ends[0]).read(Some(2)).is_err());
        assert_eq!((fake::live(), fake::refused()), (0, 1));
        fake::reset();
        for end in ends {
            unsafe { libc::close(end) };
        }
    }

    /// An adopted descriptor stays open when eval forgets its entry, and closes on `fclose()`.
    #[test]
    fn adopted_descriptors_are_borrowed_until_closed() {
        let mut path = std::env::temp_dir();
        path.push(format!("elephc-host-stream-{}", eval_tmpfile_nonce()));
        std::fs::write(&path, b"ab").unwrap();
        let descriptor = std::os::fd::IntoRawFd::into_raw_fd(File::open(&path).unwrap());
        let payload = i64::from(descriptor);
        let mut resources = EvalStreamResources::default();
        resources.adopt_host_stream(payload);
        assert_eq!(resources.read(payload, 1).as_deref(), Some(b"a".as_slice()));
        drop(resources);

        let mut resources = EvalStreamResources::default();
        resources.adopt_host_stream(payload);
        assert_eq!(resources.read(payload, 1).as_deref(), Some(b"b".as_slice()), "the offset is shared");
        assert!(resources.close(payload));
        assert_eq!(unsafe { libc::fcntl(descriptor, libc::F_GETFD) }, -1, "fclose() closes the descriptor");
        let _ = std::fs::remove_file(path);
    }
}

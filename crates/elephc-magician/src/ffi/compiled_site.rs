//! Purpose:
//! Reads the compiled caller's published call site (`_php_site`) when compiled code enters
//! the interpreter through the eval bridge.
//!
//! Called from:
//! - The eval-bridge method/static-method/object-construction FFI entries in `crate::ffi`.
//!
//! Key details:
//! - `_php_site` is the global record every compiled call site publishes before it can enter PHP
//!   code (`crate::codegen::lower_inst::core_builtins::backtrace::prepare_call_site`): a pointer
//!   to `{file descriptor, line}` with the descriptor a `{ptr, len}` pair, or `_php_site_none`.
//! - A compiled caller that dispatches a method through the eval bridge used to leave the
//!   interpreter's call site empty, so the synthetic frame it pushes for the native callee
//!   reported `file=""`, `line=0` (the dev error page's `matchRequest` frame lost its
//!   `Router.php:188` position). Propagating the published site before dispatch restores PHP's
//!   caller position for that frame and for any diagnostic raised while entering the callee.
//! - Only the FILE and LINE are taken; the directory is derived from the file, which is what
//!   `set_call_site` needs for include resolution and `__DIR__` while no eval file is active.

/// The compiled site record: `{ descriptor, line }`.
#[cfg(not(test))]
#[repr(C)]
struct CompiledSiteRecord {
    file: *const CompiledSiteDescriptor,
    line: u64,
}

/// The site's file descriptor: `{ptr, len}`.
#[cfg(not(test))]
#[repr(C)]
struct CompiledSiteDescriptor {
    ptr: *const u8,
    len: usize,
}

#[cfg(not(test))]
unsafe extern "C" {
    /// The most recent call site published by compiled code, under its C name `php_site`.
    /// The compiler defines and references it through `abi::php_site_symbol`, which applies the
    /// target's C symbol mangling exactly as Rust does here: `_php_site` on Mach-O, `php_site` on
    /// ELF. Both sides spell the one logical name; neither hard-codes a platform prefix.
    static mut php_site: *const CompiledSiteRecord;
}

/// Returns the compiled caller's `(file, directory, line)`, when one is published.
///
/// A zero descriptor names the ENTRY file, not an unknown one: the compiler leaves it out of
/// sites of the main script and the runtime resolves it to `_script_source_file`. It used to be
/// read as "no site", so a call from the main script kept the interpreter's stale position:
/// `$evalObject->compiledMethod()` on line 11 reported the line of the `eval()` that declared the
/// class. The entry path comes from the runtime's source-file hook. Only `_php_site_none` (line
/// zero) and a module without a source path leave the interpreter's position alone.
#[cfg(not(test))]
pub(crate) unsafe fn compiled_call_site(
    values: &mut impl crate::interpreter::RuntimeValueOps,
) -> Option<(String, String, i64)> {
    let record = php_site;
    if record.is_null() || (*record).line == 0 {
        return None;
    }
    let file = (*record).file;
    let path = if file.is_null() || (*file).ptr.is_null() || (*file).len == 0 {
        values.reflection_source_file().ok().flatten().filter(|path| !path.is_empty())?
    } else {
        let bytes = std::slice::from_raw_parts((*file).ptr, (*file).len);
        String::from_utf8_lossy(bytes).into_owned()
    };
    let directory = std::path::Path::new(&path)
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some((path, directory, (*record).line as i64))
}

/// Test builds link no generated runtime, so there is no compiled site to read.
#[cfg(test)]
#[cfg(not(test))]
pub(crate) unsafe fn compiled_call_site(
    _values: &mut impl crate::interpreter::RuntimeValueOps,
) -> Option<(String, String, i64)> {
    None
}

/// The `{file descriptor, line}` record the interpreter publishes as `php_site` while it runs
/// eval'd code, so a diagnostic a compiled runtime helper raises on the interpreter's behalf (a
/// NAN coerced to string, a conversion warning) names the eval'd code's own `FILE(N) : eval()'d
/// code on line L` rather than the compiled `eval()` call site that entered the interpreter.
///
/// The record is owned by the context and mutated in place, which is safe because a callee's
/// prologue copies the line and the descriptor pointer out of it. Descriptors are interned and
/// never freed or changed, so a frame that kept one keeps a valid file name.
pub(crate) struct InterpreterSite {
    record: Box<InterpreterSiteRecord>,
    /// The `php_site` values replaced by each active `enter`, restored by the matching `leave`.
    saved: Vec<usize>,
    /// The file the record currently names, so an unchanged file skips the interning lookup.
    file: String,
}

/// Layout twin of the compiled site record holding addresses as integers, so the context stays `Send`.
#[repr(C)]
struct InterpreterSiteRecord {
    file: usize,
    line: u64,
}

impl InterpreterSite {
    /// Creates an unpublished site.
    pub(crate) fn new() -> Self {
        Self {
            record: Box::new(InterpreterSiteRecord { file: 0, line: 0 }),
            saved: Vec::new(),
            file: String::new(),
        }
    }

    /// Starts publishing: remembers the compiled caller's site to put back on [`Self::leave`].
    pub(crate) fn enter(&mut self) {
        self.saved.push(Self::current());
    }

    /// Stops publishing and puts back the site that was current at the matching [`Self::enter`].
    pub(crate) fn leave(&mut self) {
        if let Some(previous) = self.saved.pop() {
            Self::restore(previous);
        }
    }

    /// Publishes `file` and `line` as the current site while an `enter` is active.
    pub(crate) fn publish(&mut self, file: &str, line: i64) {
        if self.saved.is_empty() || file.is_empty() || line <= 0 {
            return;
        }
        if self.file != file {
            self.file.clear();
            self.file.push_str(file);
            self.record.file = intern_descriptor(file);
        }
        self.record.line = line as u64;
        Self::restore(&*self.record as *const InterpreterSiteRecord as usize);
    }

    #[cfg(not(test))]
    fn current() -> usize {
        // SAFETY: `php_site` is a plain pointer-sized global the compiled program defines.
        unsafe { php_site as usize }
    }

    #[cfg(not(test))]
    fn restore(site: usize) {
        // SAFETY: as above; the value is a record address that outlives its publication.
        unsafe { php_site = site as *const CompiledSiteRecord };
    }

    #[cfg(test)]
    fn current() -> usize {
        0
    }

    #[cfg(test)]
    fn restore(_site: usize) {}
}

/// Returns the address of the interned, immortal `{ptr, len}` descriptor naming `file`.
fn intern_descriptor(file: &str) -> usize {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static DESCRIPTORS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    let mut map = DESCRIPTORS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(address) = map.get(file) {
        return *address;
    }
    let bytes: &'static [u8] = Box::leak(file.as_bytes().to_vec().into_boxed_slice());
    let descriptor: &'static [usize; 2] =
        Box::leak(Box::new([bytes.as_ptr() as usize, bytes.len()]));
    let address = descriptor as *const [usize; 2] as usize;
    map.insert(file.to_string(), address);
    address
}

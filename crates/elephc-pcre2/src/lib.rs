//! Purpose:
//! PCRE2 POSIX-wrapper compatibility shim for AOT-compiled PHP programs.
//!
//! The preg runtime helpers emitted by `src/codegen_support/runtime/system/preg_*`
//! call the PCRE2 POSIX-wrapper symbols `pcre2_regcomp` / `pcre2_regexec` /
//! `pcre2_regfree`. This crate implements those symbols in pure Rust on top of
//! the PCRE2 8-bit API (`libpcre2-8`), so compiled programs link `elephc_pcre2`
//! plus `pcre2-8` instead of the separate `pcre2-posix` library.
//!
//! Called from:
//! - Generated binaries (via the linker, as `libelephc_pcre2.a`).
//! - `cargo test -p elephc-pcre2` through the Rust test harness.
//!
//! Key details:
//! - `regex_t` / `regmatch_t` keep the PCRE2 POSIX-wrapper ABI layout that the
//!   emitted assembly expects (`re_nsub` at offset 24, 32-bit `rm_so`/`rm_eo`).
//! - Compile flags use the POSIX values for `i m s U u` and crate-private bits
//!   for the remaining php-src modifiers (`x A D n J`), plus failure bits for
//!   `/e` and unknown modifiers, matching `__rt_preg_strip`.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_void};

// PREG_* error codes, matching php-src's php_pcre.h enum order.
const PREG_NO_ERROR: c_int = 0;
const PREG_INTERNAL_ERROR: c_int = 1;
const PREG_BACKTRACK_LIMIT_ERROR: c_int = 2;
const PREG_RECURSION_LIMIT_ERROR: c_int = 3;
const PREG_BAD_UTF8_ERROR: c_int = 4;
const PREG_BAD_UTF8_OFFSET_ERROR: c_int = 5;
const PREG_JIT_STACKLIMIT_ERROR: c_int = 6;

// PCRE2 error codes involved in the php-src pcre_handle_exec_error mapping.
const PCRE2_ERR_INTERNAL: c_int = -44;
const PCRE2_ERR_BADUTFOFFSET: c_int = -36;
const PCRE2_ERR_JIT_STACKLIMIT: c_int = -46;
const PCRE2_ERR_MATCHLIMIT: c_int = -47;
const PCRE2_ERR_RECURSIONLIMIT: c_int = -53;
const PCRE2_ERR_UTF8_ERR1: c_int = -3;
const PCRE2_ERR_UTF8_ERR21: c_int = -23;

thread_local! {
    static LAST_ERROR: Cell<c_int> = const { Cell::new(PREG_NO_ERROR) };
}

/// Maps a PCRE2 error code to a PREG_* code exactly like php-src's
/// `pcre_handle_exec_error()`.
fn map_exec_error(pcre_code: c_int) -> c_int {
    match pcre_code {
        PCRE2_ERR_MATCHLIMIT => PREG_BACKTRACK_LIMIT_ERROR,
        PCRE2_ERR_RECURSIONLIMIT => PREG_RECURSION_LIMIT_ERROR,
        PCRE2_ERR_BADUTFOFFSET => PREG_BAD_UTF8_OFFSET_ERROR,
        PCRE2_ERR_JIT_STACKLIMIT => PREG_JIT_STACKLIMIT_ERROR,
        c if (PCRE2_ERR_UTF8_ERR21..=PCRE2_ERR_UTF8_ERR1).contains(&c) => PREG_BAD_UTF8_ERROR,
        _ => PREG_INTERNAL_ERROR,
    }
}

fn set_last_error(code: c_int) {
    LAST_ERROR.with(|e| e.set(code));
}

/// Returns the PREG_* code of the most recent shim operation (0 = no error).
#[no_mangle]
pub extern "C" fn elephc_pcre2_last_error() -> c_int {
    LAST_ERROR.with(|e| e.get())
}

/// Sets the PREG_* code reported by `elephc_pcre2_last_error()` (used by AOT helpers
/// that reject a REG_STARTEND window before calling into `pcre2_match`).
#[no_mangle]
pub extern "C" fn elephc_pcre2_set_last_error(code: c_int) {
    set_last_error(code);
}

/// Writes the php-src error message for the most recent shim operation into
/// `msg_ptr`/`msg_len` (a static, NUL-terminated string).
#[no_mangle]
pub unsafe extern "C" fn elephc_pcre2_last_error_msg(msg_ptr: *mut *const u8, msg_len: *mut usize) {
    let msg: &'static [u8] = match LAST_ERROR.with(|e| e.get()) {
        PREG_NO_ERROR => b"No error\0",
        PREG_INTERNAL_ERROR => b"Internal error\0",
        PREG_BACKTRACK_LIMIT_ERROR => b"Backtrack limit exhausted\0",
        PREG_RECURSION_LIMIT_ERROR => b"Recursion limit exhausted\0",
        PREG_BAD_UTF8_ERROR => b"Malformed UTF-8 characters, possibly incorrectly encoded\0",
        PREG_BAD_UTF8_OFFSET_ERROR => {
            b"The offset did not correspond to the beginning of a valid UTF-8 code point\0"
        }
        PREG_JIT_STACKLIMIT_ERROR => b"JIT stack limit exhausted\0",
        _ => b"Unknown error\0",
    };
    if !msg_ptr.is_null() {
        unsafe { *msg_ptr = msg.as_ptr() };
    }
    if !msg_len.is_null() {
        unsafe { *msg_len = msg.len() - 1 };
    }
}

// POSIX-wrapper compile flags used by the emitted `__rt_preg_strip` helper.
const REG_ICASE: c_int = 0x0001;
const REG_NEWLINE: c_int = 0x0002;
const REG_DOTALL: c_int = 0x0010;
const REG_UTF: c_int = 0x0040;
const REG_STARTEND: c_int = 0x0080;
const REG_UNGREEDY: c_int = 0x0200;
const REG_UCP: c_int = 0x0400;
// Crate-private bits for modifiers the POSIX wrapper does not standardize.
const FLAG_EXTENDED: c_int = 0x1000;
const FLAG_ANCHORED: c_int = 0x2000;
const FLAG_DOLLAR_ENDONLY: c_int = 0x4000;
const FLAG_NO_AUTO_CAPTURE: c_int = 0x8000;
const FLAG_DUPNAMES: c_int = 0x10000;
const FLAG_EVAL_UNSUPPORTED: c_int = 0x20000;
const FLAG_UNKNOWN_MODIFIER: c_int = 0x40000;

// POSIX REG_NOMATCH as used by the PCRE2 wrapper.
const REG_NOMATCH: c_int = 17;
const REG_INTERNAL_ERROR: c_int = 2;

// PCRE2 8-bit compile options.
const PCRE2_CASELESS: u32 = 0x0000_0008;
const PCRE2_DOLLAR_ENDONLY: u32 = 0x0000_0010;
const PCRE2_DOTALL: u32 = 0x0000_0020;
const PCRE2_DUPNAMES: u32 = 0x0000_0040;
const PCRE2_EXTENDED: u32 = 0x0000_0080;
const PCRE2_MULTILINE: u32 = 0x0000_0400;
const PCRE2_NO_AUTO_CAPTURE: u32 = 0x0000_2000;
const PCRE2_UCP: u32 = 0x0002_0000;
const PCRE2_UNGREEDY: u32 = 0x0004_0000;
const PCRE2_UTF: u32 = 0x0008_0000;
const PCRE2_ANCHORED: u32 = 0x8000_0000;

const PCRE2_ERROR_NOMATCH: c_int = -1;
const PCRE2_UNSET: usize = usize::MAX;

/// PCRE2 POSIX-wrapper `regex_t` layout expected by the emitted assembly.
#[repr(C)]
pub struct RegexT {
    re_pcre2_code: *mut c_void,
    re_match_data: *mut c_void,
    re_endp: *const c_char,
    re_nsub: usize,
    re_erroffset: usize,
    re_cflags: c_int,
}

/// PCRE2 POSIX-wrapper `regmatch_t` layout (32-bit offsets on Linux/macOS).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RegmatchT {
    rm_so: i32,
    rm_eo: i32,
}

unsafe extern "C" {
    fn pcre2_compile_8(
        pattern: *const u8,
        length: usize,
        options: u32,
        errorcode: *mut c_int,
        erroroffset: *mut usize,
        ccontext: *mut c_void,
    ) -> *mut c_void;
    fn pcre2_code_free_8(code: *mut c_void);
    fn pcre2_set_match_limit_8(match_data: *mut c_void, limit: u32) -> c_int;
    fn pcre2_set_depth_limit_8(match_data: *mut c_void, limit: u32) -> c_int;
    fn pcre2_match_data_create_from_pattern_8(
        code: *const c_void,
        gcontext: *mut c_void,
    ) -> *mut c_void;
    fn pcre2_match_data_free_8(match_data: *mut c_void);
    fn pcre2_match_8(
        code: *const c_void,
        subject: *const u8,
        length: usize,
        startoffset: usize,
        options: u32,
        match_data: *mut c_void,
        mcontext: *mut c_void,
    ) -> c_int;
    fn pcre2_get_ovector_count_8(match_data: *mut c_void) -> u32;
    fn pcre2_get_ovector_pointer_8(match_data: *mut c_void) -> *mut usize;
}

/// Maps the strip helper's compile flags to PCRE2 8-bit options.
fn cflags_to_options(cflags: c_int) -> Option<u32> {
    if cflags & (FLAG_EVAL_UNSUPPORTED | FLAG_UNKNOWN_MODIFIER) != 0 {
        return None;
    }
    let mut options = 0u32;
    if cflags & REG_ICASE != 0 {
        options |= PCRE2_CASELESS;
    }
    if cflags & REG_NEWLINE != 0 {
        options |= PCRE2_MULTILINE;
    }
    if cflags & REG_DOTALL != 0 {
        options |= PCRE2_DOTALL;
    }
    if cflags & REG_UTF != 0 {
        options |= PCRE2_UTF;
    }
    if cflags & REG_UCP != 0 {
        options |= PCRE2_UCP;
    }
    if cflags & REG_UNGREEDY != 0 {
        options |= PCRE2_UNGREEDY;
    }
    if cflags & FLAG_EXTENDED != 0 {
        options |= PCRE2_EXTENDED;
    }
    if cflags & FLAG_ANCHORED != 0 {
        options |= PCRE2_ANCHORED;
    }
    if cflags & FLAG_DOLLAR_ENDONLY != 0 {
        options |= PCRE2_DOLLAR_ENDONLY;
    }
    if cflags & FLAG_NO_AUTO_CAPTURE != 0 {
        options |= PCRE2_NO_AUTO_CAPTURE;
    }
    if cflags & FLAG_DUPNAMES != 0 {
        options |= PCRE2_DUPNAMES;
    }
    Some(options)
}

/// Shared compile implementation: `pattern` must be valid for `pattern_len` bytes.
///
/// # Safety
/// `preg` must point to a writable `RegexT`; `pattern` must be valid for `pattern_len` bytes.
unsafe fn regcomp_impl(
    preg: *mut RegexT,
    pattern: *const u8,
    pattern_len: usize,
    cflags: c_int,
) -> c_int {
    set_last_error(PREG_NO_ERROR);
    if preg.is_null() || pattern.is_null() {
        set_last_error(PREG_INTERNAL_ERROR);
        return REG_INTERNAL_ERROR;
    }
    let Some(options) = cflags_to_options(cflags) else {
        // /e or unknown modifier: php-src fails compilation the same way.
        set_last_error(PREG_INTERNAL_ERROR);
        return REG_INTERNAL_ERROR;
    };
    let mut errorcode: c_int = 0;
    let mut erroroffset: usize = 0;
    let code = unsafe {
        pcre2_compile_8(
            pattern,
            pattern_len,
            options,
            &mut errorcode,
            &mut erroroffset,
            std::ptr::null_mut(),
        )
    };
    if code.is_null() {
        // php-src reports compilation failure as PCRE2_ERROR_INTERNAL.
        set_last_error(map_exec_error(PCRE2_ERR_INTERNAL));
        unsafe {
            (*preg).re_erroffset = erroroffset;
            (*preg).re_cflags = cflags;
        }
        return REG_INTERNAL_ERROR;
    }
    let match_data =
        unsafe { pcre2_match_data_create_from_pattern_8(code, std::ptr::null_mut()) };
    if !match_data.is_null() {
        // php-src defaults: pcre.backtrack_limit=1000000, pcre.recursion_limit=100000.
        unsafe {
            pcre2_set_match_limit_8(match_data, 1_000_000);
            pcre2_set_depth_limit_8(match_data, 100_000);
        }
    }
    let nsub = if match_data.is_null() {
        0
    } else {
        (unsafe { pcre2_get_ovector_count_8(match_data) }) as usize
    };
    unsafe {
        (*preg).re_pcre2_code = code;
        (*preg).re_match_data = match_data;
        (*preg).re_endp = pattern.add(pattern_len) as *const c_char;
        (*preg).re_nsub = nsub.saturating_sub(1);
        (*preg).re_erroffset = 0;
        (*preg).re_cflags = cflags;
    }
    0
}

/// Compiles a C-string pattern through PCRE2, filling the POSIX `regex_t`.
///
/// # Safety
/// `preg` must point to a writable `RegexT`; `pattern` must be a valid C string.
#[no_mangle]
pub unsafe extern "C" fn pcre2_regcomp(
    preg: *mut RegexT,
    pattern: *const c_char,
    cflags: c_int,
) -> c_int {
    if pattern.is_null() {
        return REG_INTERNAL_ERROR;
    }
    let bytes = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    unsafe { regcomp_impl(preg, bytes.as_ptr(), bytes.len(), cflags) }
}

/// Length-explicit variant of `pcre2_regcomp`: the pattern may contain NUL bytes.
///
/// # Safety
/// `preg` must point to a writable `RegexT`; `pattern` must be valid for `pattern_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn pcre2_regcomp_len(
    preg: *mut RegexT,
    pattern: *const u8,
    pattern_len: usize,
    cflags: c_int,
) -> c_int {
    unsafe { regcomp_impl(preg, pattern, pattern_len, cflags) }
}

/// Shared match implementation: `subject` must be valid for `subject_len` bytes.
///
/// # Safety
/// All pointers must be valid for the described buffers.
unsafe fn regexec_impl(
    preg: *const RegexT,
    subject: *const u8,
    subject_len: usize,
    nmatch: usize,
    pmatch: *mut RegmatchT,
    eflags: c_int,
) -> c_int {
    set_last_error(PREG_NO_ERROR);
    if preg.is_null() || subject.is_null() {
        set_last_error(PREG_INTERNAL_ERROR);
        return REG_INTERNAL_ERROR;
    }
    let preg = unsafe { &*preg };
    if preg.re_pcre2_code.is_null() {
        set_last_error(PREG_INTERNAL_ERROR);
        return REG_INTERNAL_ERROR;
    }
    let (start, end) = if eflags & REG_STARTEND != 0 && !pmatch.is_null() {
        let window = unsafe { *pmatch };
        let raw_start = window.rm_so.max(0) as usize;
        // php-src reports PREG_INTERNAL_ERROR when the start offset lies beyond the
        // subject instead of silently clamping the REG_STARTEND window.
        if raw_start > subject_len {
            set_last_error(PREG_INTERNAL_ERROR);
            return REG_INTERNAL_ERROR;
        }
        let end = if window.rm_eo < 0 {
            subject_len
        } else {
            (window.rm_eo as usize).min(subject_len)
        };
        (raw_start, end.max(raw_start))
    } else {
        (0, subject_len)
    };
    // Forward the caller's execution flags (PCRE2_ANCHORED, PCRE2_NOTEMPTY_ATSTART, …) to
    // pcre2_match; only the POSIX REG_STARTEND window bit is consumed locally above.
    let options = (eflags & !REG_STARTEND) as u32;
    let rc = unsafe {
        pcre2_match_8(
            preg.re_pcre2_code,
            subject,
            subject_len,
            start,
            options,
            preg.re_match_data,
            std::ptr::null_mut(),
        )
    };
    if rc == PCRE2_ERROR_NOMATCH {
        return REG_NOMATCH;
    }
    if rc < 0 {
        set_last_error(map_exec_error(rc));
        return REG_INTERNAL_ERROR;
    }
    if !pmatch.is_null() {
        let count = (unsafe { pcre2_get_ovector_count_8(preg.re_match_data) }) as usize;
        let ovector = unsafe { pcre2_get_ovector_pointer_8(preg.re_match_data) };
        let limit = nmatch.min(count);
        for index in 0..limit {
            let pair_start = unsafe { *ovector.add(index * 2) };
            let pair_end = unsafe { *ovector.add(index * 2 + 1) };
            let slot = unsafe { &mut *pmatch.add(index) };
            if pair_start == PCRE2_UNSET || pair_end == PCRE2_UNSET {
                slot.rm_so = -1;
                slot.rm_eo = -1;
            } else {
                slot.rm_so = pair_start as i32;
                slot.rm_eo = pair_end as i32;
            }
        }
        for index in limit..nmatch {
            let slot = unsafe { &mut *pmatch.add(index) };
            slot.rm_so = -1;
            slot.rm_eo = -1;
        }
        // Keep the REG_STARTEND window semantics: report offsets relative to
        // the window start like the POSIX wrapper does not; PCRE2 ovector is
        // absolute, which is what the emitted helpers consume.
        let _ = end;
    }
    0
}

/// Executes a compiled regex against a C-string subject, filling `pmatch`.
///
/// With `REG_STARTEND`, `pmatch[0].rm_so`/`rm_eo` carry the subject window.
///
/// # Safety
/// All pointers must be valid for the described buffers.
#[no_mangle]
pub unsafe extern "C" fn pcre2_regexec(
    preg: *const RegexT,
    subject: *const c_char,
    nmatch: usize,
    pmatch: *mut RegmatchT,
    eflags: c_int,
) -> c_int {
    if subject.is_null() {
        return REG_INTERNAL_ERROR;
    }
    let subject_bytes = unsafe { CStr::from_ptr(subject) }.to_bytes();
    unsafe { regexec_impl(preg, subject_bytes.as_ptr(), subject_bytes.len(), nmatch, pmatch, eflags) }
}

/// Length-explicit variant of `pcre2_regexec`: the subject may contain NUL bytes.
///
/// # Safety
/// All pointers must be valid for the described buffers.
#[no_mangle]
pub unsafe extern "C" fn pcre2_regexec_len(
    preg: *const RegexT,
    subject: *const u8,
    subject_len: usize,
    nmatch: usize,
    pmatch: *mut RegmatchT,
    eflags: c_int,
) -> c_int {
    unsafe { regexec_impl(preg, subject, subject_len, nmatch, pmatch, eflags) }
}

/// Releases a compiled regex.
///
/// # Safety
/// `preg` must have been filled by `pcre2_regcomp`.
#[no_mangle]
pub unsafe extern "C" fn pcre2_regfree(preg: *mut RegexT) {
    if preg.is_null() {
        return;
    }
    let preg = unsafe { &mut *preg };
    unsafe {
        if !preg.re_match_data.is_null() {
            pcre2_match_data_free_8(preg.re_match_data);
            preg.re_match_data = std::ptr::null_mut();
        }
        if !preg.re_pcre2_code.is_null() {
            pcre2_code_free_8(preg.re_pcre2_code);
            preg.re_pcre2_code = std::ptr::null_mut();
        }
    }
    preg.re_nsub = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(pattern: &str, cflags: c_int) -> RegexT {
        let mut preg = RegexT {
            re_pcre2_code: std::ptr::null_mut(),
            re_match_data: std::ptr::null_mut(),
            re_endp: std::ptr::null(),
            re_nsub: 0,
            re_erroffset: 0,
            re_cflags: 0,
        };
        let c = std::ffi::CString::new(pattern).unwrap();
        let rc = unsafe { pcre2_regcomp(&mut preg, c.as_ptr(), cflags) };
        assert_eq!(rc, 0, "compile failed for {pattern:?}");
        preg
    }

    fn free(preg: &mut RegexT) {
        unsafe { pcre2_regfree(preg) };
    }

    #[test]
    fn regcomp_regexec_basic() {
        let mut preg = compile("a(b+)c", 0);
        assert_eq!(preg.re_nsub, 1);
        let subject = std::ffi::CString::new("xxabbbc").unwrap();
        let mut pmatch = [RegmatchT { rm_so: -1, rm_eo: -1 }; 2];
        let rc = unsafe { pcre2_regexec(&preg, subject.as_ptr(), 2, pmatch.as_mut_ptr(), 0) };
        assert_eq!(rc, 0);
        assert_eq!((pmatch[0].rm_so, pmatch[0].rm_eo), (2, 7));
        assert_eq!((pmatch[1].rm_so, pmatch[1].rm_eo), (3, 6));
        free(&mut preg);
    }

    #[test]
    fn regcomp_regexec_nomatch_and_modifiers() {
        let mut preg = compile("^abc$", FLAG_ANCHORED);
        let subject = std::ffi::CString::new("xabc").unwrap();
        let mut pmatch = [RegmatchT { rm_so: -1, rm_eo: -1 }; 1];
        let rc = unsafe { pcre2_regexec(&preg, subject.as_ptr(), 1, pmatch.as_mut_ptr(), 0) };
        assert_eq!(rc, REG_NOMATCH);
        free(&mut preg);

        let mut preg2 = compile("ABC", REG_ICASE);
        let subject2 = std::ffi::CString::new("abc").unwrap();
        let rc2 = unsafe { pcre2_regexec(&preg2, subject2.as_ptr(), 1, pmatch.as_mut_ptr(), 0) };
        assert_eq!(rc2, 0);
        free(&mut preg2);
    }

    #[test]
    fn regcomp_len_regexec_len_support_nul_bytes() {
        // Pattern with an embedded NUL via the length-explicit compile path.
        let pattern: &[u8] = b"a\0b";
        let mut preg = RegexT {
            re_pcre2_code: std::ptr::null_mut(),
            re_match_data: std::ptr::null_mut(),
            re_endp: std::ptr::null(),
            re_nsub: 0,
            re_erroffset: 0,
            re_cflags: 0,
        };
        let rc = unsafe { pcre2_regcomp_len(&mut preg, pattern.as_ptr(), pattern.len(), 0) };
        assert_eq!(rc, 0, "length-explicit compile failed");
        // Subject containing NUL bytes, matched via the length-explicit path.
        let subject: &[u8] = b"xxa\0byy";
        let mut pmatch = [RegmatchT { rm_so: -1, rm_eo: -1 }; 1];
        let rc = unsafe {
            pcre2_regexec_len(&preg, subject.as_ptr(), subject.len(), 1, pmatch.as_mut_ptr(), 0)
        };
        assert_eq!(rc, 0);
        assert_eq!((pmatch[0].rm_so, pmatch[0].rm_eo), (2, 5));
        // A C-string subject would stop at the NUL; the length-based path must
        // still match past it.
        let subject2: &[u8] = b"a\0"; // 'b' missing after NUL
        let rc2 = unsafe {
            pcre2_regexec_len(&preg, subject2.as_ptr(), subject2.len(), 1, pmatch.as_mut_ptr(), 0)
        };
        assert_eq!(rc2, REG_NOMATCH);
        free(&mut preg);
    }

    #[test]
    fn last_error_tracking_matches_php_src() {
        assert_eq!(elephc_pcre2_last_error(), PREG_NO_ERROR);
        // Successful compile+match resets the error to PREG_NO_ERROR.
        let mut preg = compile("a", 0);
        let subject = std::ffi::CString::new("xa").unwrap();
        let mut pmatch = [RegmatchT { rm_so: -1, rm_eo: -1 }; 1];
        assert_eq!(unsafe { pcre2_regexec(&preg, subject.as_ptr(), 1, pmatch.as_mut_ptr(), 0) }, 0);
        assert_eq!(elephc_pcre2_last_error(), PREG_NO_ERROR);
        // NOMATCH is not an error.
        assert_eq!(unsafe { pcre2_regexec(&preg, subject.as_ptr(), 1, pmatch.as_mut_ptr(), 0) }, 0);
        let subject2 = std::ffi::CString::new("zz").unwrap();
        assert_eq!(unsafe { pcre2_regexec(&preg, subject2.as_ptr(), 1, pmatch.as_mut_ptr(), 0) }, REG_NOMATCH);
        assert_eq!(elephc_pcre2_last_error(), PREG_NO_ERROR);
        free(&mut preg);
        // Compile failure maps to PREG_INTERNAL_ERROR with php-src's message.
        let mut bad = RegexT {
            re_pcre2_code: std::ptr::null_mut(),
            re_match_data: std::ptr::null_mut(),
            re_endp: std::ptr::null(),
            re_nsub: 0,
            re_erroffset: 0,
            re_cflags: 0,
        };
        let c = std::ffi::CString::new("(unclosed").unwrap();
        assert_ne!(unsafe { pcre2_regcomp(&mut bad, c.as_ptr(), 0) }, 0);
        assert_eq!(elephc_pcre2_last_error(), PREG_INTERNAL_ERROR);
        let mut p: *const u8 = std::ptr::null();
        let mut l: usize = 0;
        unsafe { elephc_pcre2_last_error_msg(&mut p, &mut l) };
        assert_eq!(unsafe { std::slice::from_raw_parts(p, l) }, b"Internal error");
        // Unknown modifier also fails with PREG_INTERNAL_ERROR.
        assert_ne!(unsafe { pcre2_regcomp(&mut bad, c.as_ptr(), FLAG_UNKNOWN_MODIFIER) }, 0);
        assert_eq!(elephc_pcre2_last_error(), PREG_INTERNAL_ERROR);
    }

    #[test]
    fn regcomp_rejects_eval_and_unknown_modifiers() {
        let mut preg = RegexT {
            re_pcre2_code: std::ptr::null_mut(),
            re_match_data: std::ptr::null_mut(),
            re_endp: std::ptr::null(),
            re_nsub: 0,
            re_erroffset: 0,
            re_cflags: 0,
        };
        let c = std::ffi::CString::new("a").unwrap();
        assert_ne!(unsafe { pcre2_regcomp(&mut preg, c.as_ptr(), FLAG_EVAL_UNSUPPORTED) }, 0);
        assert_ne!(unsafe { pcre2_regcomp(&mut preg, c.as_ptr(), FLAG_UNKNOWN_MODIFIER) }, 0);
    }
}

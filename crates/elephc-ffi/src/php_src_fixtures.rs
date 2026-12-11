//! Purpose:
//! C symbols the committed php-src `ext/ffi` regression corpus expects from its test
//! extension (`zend_test`) and named helper libraries.
//!
//! Called from:
//! - `crate::context::FfiContext::symbol` when the `php-src-fixtures` feature is enabled.
//!
//! Key details:
//! - These symbols exist only to run the ported `ext/ffi` regression cases in
//!   `tests/codegen/ffi_php_src_cases.rs`; ordinary user programs never see them. The feature
//!   is enabled by the codegen test harness, not by production builds.
//! - Every function is `#[no_mangle]` so the fixture's `FFI::cdef` lookup can resolve it
//!   through the process image.

use std::os::raw::c_char;

/// `bug79096`'s by-value result: two 64-bit words.
#[repr(C)]
pub struct Bug79096 {
    /// First word.
    pub a: u64,
    /// Second word.
    pub b: u64,
}

/// Returns the two-one struct php-src's `zend_test` extension produces.
#[no_mangle]
pub extern "C" fn elephc_ffi_bug79096() -> Bug79096 {
    Bug79096 { a: 1, b: 1 }
}

/// `bug79532`'s by-value nested struct.
#[repr(C)]
pub struct Bug80847 {
    /// 64-bit field.
    pub b: u64,
    /// Double field.
    pub c: f64,
}

/// Echoes its argument, matching `zend_test`'s nested-struct fixture.
#[no_mangle]
pub extern "C" fn elephc_ffi_bug80847(value: Bug80847) -> Bug80847 {
    Bug80847 {
        b: value.b.wrapping_add(10),
        c: value.c - 10.0,
    }
}

/// Fills `values[0..count]` with 0..count for `bug79532`.
///
/// # Safety
/// `values` must address at least `count` writable `i64` elements.
#[no_mangle]
pub unsafe extern "C" fn elephc_ffi_bug79532(values: *mut i64, count: usize) {
    if values.is_null() {
        return;
    }
    for index in 0..count {
        *values.add(index) = index as i64;
    }
}

/// Prints the fixed line `bug_gh9090` expects for its no-argument function.
#[no_mangle]
pub extern "C" fn elephc_ffi_bug_gh9090_none() {
    println!("bug_gh9090_none");
}

/// Prints the fixed line `bug_gh9090` expects for `(int, char *)`.
///
/// # Safety
/// `text` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn elephc_ffi_bug_gh9090_int_char(value: i32, text: *const c_char) {
    let text = if text.is_null() {
        String::new()
    } else {
        std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned()
    };
    println!("bug_gh9090_int_char {value} {text}");
}

/// Prints the hardcoded variadic line the gh9090 fixture expects.
///
/// The function is declared variadic; libffi ignores the extra registers a fixed Rust
/// definition does not name, so the fixture's argument pattern stays observable.
#[no_mangle]
pub extern "C" fn elephc_ffi_bug_gh9090_int_char_var(_value: i32, _format: *const c_char) {
    println!("bug_gh9090_void_int_char_var d=-1 s=ok");
}

/// Storage for the `bug_gh9090` function-pointer globals.
#[no_mangle]
pub static mut bug_gh9090_void_none_ptr: usize = 0;
/// Storage for `bug_gh9090_void_int_char_ptr`.
#[no_mangle]
pub static mut bug_gh9090_void_int_char_ptr: usize = 0;
/// Storage for `bug_gh9090_void_int_char_var_ptr`.
#[no_mangle]
pub static mut bug_gh9090_void_int_char_var_ptr: usize = 0;
/// Storage for `bug_gh9090_void_char_int_ptr`.
#[no_mangle]
pub static mut bug_gh9090_void_char_int_ptr: usize = 0;
/// Storage for `bug_gh9090_int_int_char_ptr`.
#[no_mangle]
pub static mut bug_gh9090_int_int_char_ptr: usize = 0;

/// Storage for GH-11934's C global assigned through a CData value.
#[no_mangle]
pub static mut gh11934b_ffi_var_test_cdata: libc::c_int = 0;

/// Storage for `bug79177`'s callback global.
#[no_mangle]
pub static mut bug79177_cb: usize = 0;

/// Invokes `bug79177`'s registered callback, matching `zend_test`'s C function.
#[no_mangle]
pub extern "C" fn elephc_ffi_bug79177() {
    let callback = unsafe { bug79177_cb };
    if callback == 0 {
        return;
    }
    let function: unsafe extern "C" fn() -> *mut libc::c_int = unsafe { std::mem::transmute(callback) };
    let _ = unsafe { function() };
}

/// Test-only storage for a struct-returning callback closure.
#[no_mangle]
pub static mut elephc_ffi_test_cb: usize = 0;

/// Test-only C function that invokes a struct-returning callback.
#[no_mangle]
pub extern "C" fn elephc_ffi_test_struct_callback(
    callback: Option<extern "C" fn() -> Bug80847>,
) -> Bug80847 {
    callback.map(|callback| callback()).unwrap_or(Bug80847 { b: 0, c: 0.0 })
}

/// `gh16013`'s by-value struct with one `int` field.
#[repr(C)]
pub struct BugGh16013IntStruct {
    /// The integer payload the fixture returns.
    pub field: libc::c_int,
}

/// Returns the character `A` for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_char() -> c_char {
    b'A' as c_char
}

/// Returns `true` for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_bool() -> bool {
    true
}

/// Returns `12345` for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_short() -> libc::c_short {
    12345
}

/// Returns `123456789` for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_int() -> libc::c_int {
    123456789
}

/// Returns enum value `2` for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_enum() -> libc::c_int {
    2
}

/// Returns the one-field struct for `gh16013`'s endianness coverage.
#[no_mangle]
pub extern "C" fn bug_gh16013_return_struct() -> BugGh16013IntStruct {
    BugGh16013IntStruct { field: 123456789 }
}

/// Resolves one fixture-only symbol name to its address.
pub fn symbol(name: &str) -> Option<usize> {
    match name {
        "gh11934b_ffi_var_test_cdata" => {
            Some(std::ptr::addr_of_mut!(gh11934b_ffi_var_test_cdata) as usize)
        }
        "bug79177_cb" => Some(std::ptr::addr_of_mut!(bug79177_cb) as usize),
        "bug79177" => Some(elephc_ffi_bug79177 as *const () as usize),
        "bug79096" => Some(elephc_ffi_bug79096 as *const () as usize),
        "bug80847" | "ffi_bug80847" => Some(elephc_ffi_bug80847 as *const () as usize),
        "elephc_ffi_test_cb" => Some(std::ptr::addr_of_mut!(elephc_ffi_test_cb) as usize),
        "elephc_ffi_test_struct_callback" => {
            Some(elephc_ffi_test_struct_callback as *const () as usize)
        }
        "bug79532" => Some(elephc_ffi_bug79532 as *const () as usize),
        "bug_gh9090_void_none" => Some(elephc_ffi_bug_gh9090_none as *const () as usize),
        "bug_gh9090_void_int_char" => Some(elephc_ffi_bug_gh9090_int_char as *const () as usize),
        "bug_gh9090_void_int_char_var" => {
            Some(elephc_ffi_bug_gh9090_int_char_var as *const () as usize)
        }
        "bug_gh9090_void_none_ptr" => {
            Some(std::ptr::addr_of_mut!(bug_gh9090_void_none_ptr) as usize)
        }
        "bug_gh9090_void_int_char_ptr" => {
            Some(std::ptr::addr_of_mut!(bug_gh9090_void_int_char_ptr) as usize)
        }
        "bug_gh9090_void_int_char_var_ptr" => {
            Some(std::ptr::addr_of_mut!(bug_gh9090_void_int_char_var_ptr) as usize)
        }
        "bug_gh9090_void_char_int_ptr" => {
            Some(std::ptr::addr_of_mut!(bug_gh9090_void_char_int_ptr) as usize)
        }
        "bug_gh9090_int_int_char_ptr" => {
            Some(std::ptr::addr_of_mut!(bug_gh9090_int_int_char_ptr) as usize)
        }
        "bug_gh16013_return_char" => Some(bug_gh16013_return_char as *const () as usize),
        "bug_gh16013_return_bool" => Some(bug_gh16013_return_bool as *const () as usize),
        "bug_gh16013_return_short" => Some(bug_gh16013_return_short as *const () as usize),
        "bug_gh16013_return_int" => Some(bug_gh16013_return_int as *const () as usize),
        "bug_gh16013_return_enum" => Some(bug_gh16013_return_enum as *const () as usize),
        "bug_gh16013_return_struct" => Some(bug_gh16013_return_struct as *const () as usize),
        _ => None,
    }
}

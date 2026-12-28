//! Purpose:
//! Emits the runtime behind ext/standard's process information builtins: the script identity
//! readers `getmyuid()`, `getmygid()`, `getmyinode()`, `getlastmod()` and
//! `get_current_user()`, and `getrusage()` and `sys_getloadavg()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::process_info`.
//!
//! Key details:
//! - php-src's script is the file it runs; a compiled program's is its executable. php-src
//!   stats the script's path, so the helper stats the executable's path too, the one
//!   `PHP_BINARY` reports: Linux reads the `/proc/self/exe` link, Apple targets ask dyld
//!   (`_NSGetExecutablePath()`) and canonicalize its answer with `realpath()`, since dyld may
//!   answer the relative path the program was started with. Reading the link rather than
//!   stating it also keeps the answer right under qemu's user-mode emulation, which resolves
//!   only the link to the guest program.
//! - Every frame size is a multiple of 16, so libc and the runtime helpers are called with
//!   an aligned stack.
//! - `__rt_script_stat` stats once per process and keeps the answer, as php-src's
//!   `php_statpage()` keeps it for the request. When the stat fails it records the process's
//!   `getuid()` and `getgid()` with an inode and a time of -1, as php-src does, so
//!   `getmyinode()` and `getlastmod()` answer `false` and `get_current_user()` `""`.
//! - `get_current_user()` resolves the owner with `getpwuid_r()`, growing its buffer on
//!   `ERANGE` as php-src does, and answers `""` for an unknown uid.
//! - `getrusage()` boxes php-src's seventeen entries in php-src's order. The `tv_usec`
//!   fields are read as 32-bit values: Darwin declares them `int32_t`, and Linux's 64-bit
//!   field holds the same value below one million in its low half.
//! - The `struct stat` field offsets differ between Linux x86_64, Linux AArch64 and Darwin;
//!   `struct rusage` has the same layout on every supported target.

use elephc_memoir::buffers::native_words;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::{Arch, Platform, Target}};

/// `getmyuid()`'s selector of `__rt_script_identity`.
pub(crate) const SCRIPT_UID: i64 = 0;
/// `getmygid()`'s selector of `__rt_script_identity`.
pub(crate) const SCRIPT_GID: i64 = 1;
/// `getmyinode()`'s selector of `__rt_script_identity`.
pub(crate) const SCRIPT_INODE: i64 = 2;
/// `getlastmod()`'s selector of `__rt_script_identity`.
pub(crate) const SCRIPT_MTIME: i64 = 3;

/// The four words of the executable's identity, in selector order: uid, gid, inode, mtime.
const IDENTITY: &str = "_rt_script_identity";
/// 0 before the executable was stat'd, 1 after a successful stat, 2 after a failed one.
const STATE: &str = "_rt_script_stat_state";
/// The procfs link to the running executable, NUL-terminated for `readlink()`.
const PROC_EXE: &str = "_rt_script_proc_exe";
/// The bytes the executable's path may take, its NUL terminator included.
const PATH_CAPACITY: usize = 4096;

const STATE_UNKNOWN: i64 = 0;
const STATE_FOUND: i64 = 1;
const STATE_FAILED: i64 = 2;

pub(super) const TAG_INT: i64 = 0;
const TAG_FLOAT: i64 = 2;
pub(super) const TAG_BOOL: i64 = 3;
const TAG_HASH: i64 = 5;
pub(super) const HASH_VALUE_MIXED: i64 = 7;

/// `ERANGE`, the `getpwuid_r()` answer for a buffer too small, on Linux and Darwin alike.
const ERANGE: i64 = 34;
/// `RUSAGE_CHILDREN` on Linux and Darwin alike (`RUSAGE_SELF` is 0).
const RUSAGE_CHILDREN: i64 = -1;

/// The `struct rusage` entries php-src's `getrusage()` adds, in its order: the key, the
/// byte offset of the field, and whether it is a 32-bit `tv_usec`.
const RUSAGE_ENTRIES: [(&str, usize, bool); 17] = [
    ("ru_oublock", 96, false),
    ("ru_inblock", 88, false),
    ("ru_msgsnd", 104, false),
    ("ru_msgrcv", 112, false),
    ("ru_maxrss", 32, false),
    ("ru_ixrss", 40, false),
    ("ru_idrss", 48, false),
    ("ru_minflt", 64, false),
    ("ru_majflt", 72, false),
    ("ru_nsignals", 120, false),
    ("ru_nvcsw", 128, false),
    ("ru_nivcsw", 136, false),
    ("ru_nswap", 80, false),
    ("ru_utime.tv_usec", 8, true),
    ("ru_utime.tv_sec", 0, false),
    ("ru_stime.tv_usec", 24, true),
    ("ru_stime.tv_sec", 16, false),
];

// `__rt_script_stat`: the dyld capacity word, then the stat buffer, the path, and the
// canonical path `realpath()` writes on Apple targets.
const S_CAPACITY: usize = 8;
const S_STAT: usize = 160;
const S_PATH: usize = S_STAT + PATH_CAPACITY;
const S_REAL: usize = S_PATH + PATH_CAPACITY;
const STAT_FRAME: usize = S_REAL + 16;

// `__rt_script_identity`.
const I_WHICH: usize = 8;
const IDENTITY_FRAME: usize = 32;

// `__rt_get_current_user`: the buffer, its size, getpwuid_r()'s answer, the persisted
// string, then the `struct passwd` (48 bytes on glibc, 72 on Darwin).
const U_BUFFER: usize = 8;
const U_SIZE: usize = 16;
const U_ENTRY: usize = 24;
const U_TEXT: usize = 32;
const U_TEXT_LEN: usize = 40;
const U_PASSWD: usize = 128;
const USER_FRAME: usize = U_PASSWD + 16;

// `__rt_getrusage` and `__rt_sys_getloadavg`: the hash, the boxed result, the C buffer.
const R_HASH: usize = 8;
const R_RESULT: usize = 16;
const R_USAGE: usize = 176;
const RUSAGE_FRAME: usize = R_USAGE + 16;
const L_LOADS: usize = 48;
const LOAD_FRAME: usize = L_LOADS + 16;

/// Emits `__rt_script_stat`, `__rt_script_identity`, `__rt_get_current_user`,
/// `__rt_getrusage` and `__rt_sys_getloadavg`.
pub fn emit_process_info(emitter: &mut Emitter) {
    assert!(S_STAT - 144 >= S_CAPACITY && U_PASSWD - 80 >= U_TEXT_LEN && R_USAGE - 144 >= R_RESULT);
    emit_script_stat(emitter);
    emit_script_identity(emitter);
    emit_get_current_user(emitter);
    emit_getrusage(emitter);
    emit_sys_getloadavg(emitter);
}

/// Emits the identity words, the stat state, the procfs path and the `getrusage()` keys.
pub(crate) fn emit_process_info_data(out: &mut String, target: Target) {
    out.push_str(&crate::codegen_support::data_section::comm_directive(IDENTITY, 32, target));
    out.push_str(&crate::codegen_support::data_section::comm_directive(STATE, 8, target));
    out.push_str(&format!(".globl {PROC_EXE}\n{PROC_EXE}:\n    .asciz \"/proc/self/exe\"\n"));
    for (index, (key, _, _)) in RUSAGE_ENTRIES.iter().enumerate() {
        let symbol = rusage_key(index);
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{key}\"\n"));
    }
}

/// Returns the data symbol of the `index`th `getrusage()` key.
fn rusage_key(index: usize) -> String {
    format!("_rt_rusage_key_{index}")
}

/// Returns the offsets of `st_ino`, `st_uid`, `st_gid` and `st_mtime` in `struct stat`.
fn stat_offsets(target: Target) -> (usize, usize, usize, usize) {
    match (target.platform, target.arch) {
        (Platform::Linux, Arch::X86_64) => (8, 28, 32, 88),
        (Platform::Linux, Arch::AArch64) => (8, 24, 28, 88),
        _ => (8, 16, 20, 48),
    }
}

/// Zero-extends the 32-bit `uid_t` / `gid_t` a libc call left in the result register.
fn zero_extend_result(a: &mut Asm<'_>) {
    match a.e.target.arch {
        Arch::AArch64 => a.e.instruction("mov w0, w0"),                         // keep the unsigned 32-bit id and clear the upper half
        Arch::X86_64 => a.e.instruction("mov eax, eax"),                        // keep the unsigned 32-bit id and clear the upper half
    }
}

/// Emits `__rt_script_stat`, which fills the identity words on its first call.
///
/// Takes and returns nothing and follows the C ABI.
fn emit_script_stat(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stat the running executable once ---");
    emitter.label_global("__rt_script_stat");
    abi::emit_frame_prologue(emitter, STAT_FRAME);
    let target = emitter.target;
    let (ino, uid, gid, mtime) = stat_offsets(target);
    let stat = target.extern_symbol("stat");
    let mut a = Asm::new(emitter, "__rt_script_stat");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    abi::emit_load_symbol_to_reg(a.e, t0, STATE, 0);
    a.bri(Cond::Ne, t0, STATE_UNKNOWN, "done");

    if target.platform == Platform::MacOS {
        a.note("-- ask dyld where the executable is --");
        a.li(t0, PATH_CAPACITY as i64);
        a.store(t0, S_CAPACITY);
        let (path, capacity) = (a.arg(0), a.arg(1));
        a.area(path, S_PATH);
        a.area(capacity, S_CAPACITY);
        let dyld = a.e.target.extern_symbol("_NSGetExecutablePath");
        a.call(&dyld);
        a.sign_extend(ret, 4);
        a.bri(Cond::Ne, ret, 0, "failed");
        a.note("-- canonicalize it as PHP_BINARY does, keeping dyld's path when that fails --");
        let realpath = a.e.target.extern_symbol("realpath");
        let (path, resolved) = (a.arg(0), a.arg(1));
        a.area(path, S_PATH);
        a.area(resolved, S_REAL);
        a.call(&realpath);
        a.bri(Cond::Ne, ret, 0, "resolved");
        a.area(ret, S_PATH);
        a.label("resolved");
        let path = a.arg(0);
        a.mov(path, ret);
    } else {
        a.note("-- read the procfs link to the executable and terminate the path --");
        let readlink = a.e.target.extern_symbol("readlink");
        let (link, path, capacity) = (a.arg(0), a.arg(1), a.arg(2));
        a.symbol(link, PROC_EXE);
        a.area(path, S_PATH);
        a.li(capacity, PATH_CAPACITY as i64 - 1);
        a.call(&readlink);
        a.bri(Cond::Lt, ret, 0, "failed");
        a.area(t0, S_PATH);
        a.li(t1, 0);
        a.strb(t1, t0, ret);
        let path = a.arg(0);
        a.area(path, S_PATH);
    }
    let buffer = a.arg(1);
    a.area(buffer, S_STAT);
    a.call(&stat);
    a.sign_extend(ret, 4);
    a.bri(Cond::Ne, ret, 0, "failed");

    a.note("-- keep the owner, the group, the inode and the modification time --");
    // The symbol store helpers borrow a scratch register on AArch64 that is also `t0`, so
    // both bases stay in registers and the words are copied with plain relative stores.
    a.area(t0, S_STAT);
    a.symbol(t3, IDENTITY);
    for (offset, slot) in [(uid, SCRIPT_UID), (gid, SCRIPT_GID)] {
        a.li(t1, offset as i64);
        a.load_le(t2, t0, t1, 4);
        a.store_word(t2, t3, slot as usize * 8);
    }
    for (offset, slot) in [(ino, SCRIPT_INODE), (mtime, SCRIPT_MTIME)] {
        a.load_word(t2, t0, offset);
        a.store_word(t2, t3, slot as usize * 8);
    }
    a.li(t0, STATE_FOUND);
    abi::emit_store_reg_to_symbol(a.e, t0, STATE, 0);
    a.jmp("done");

    a.label("failed");
    a.note("-- php-src falls back to the process's ids and leaves the inode and time at -1 --");
    let getuid = a.e.target.extern_symbol("getuid");
    let getgid = a.e.target.extern_symbol("getgid");
    a.call(&getuid);
    zero_extend_result(&mut a);
    abi::emit_store_reg_to_symbol(a.e, ret, IDENTITY, SCRIPT_UID as usize * 8);
    a.call(&getgid);
    zero_extend_result(&mut a);
    abi::emit_store_reg_to_symbol(a.e, ret, IDENTITY, SCRIPT_GID as usize * 8);
    a.li(t0, -1);
    abi::emit_store_reg_to_symbol(a.e, t0, IDENTITY, SCRIPT_INODE as usize * 8);
    abi::emit_store_reg_to_symbol(a.e, t0, IDENTITY, SCRIPT_MTIME as usize * 8);
    a.li(t0, STATE_FAILED);
    abi::emit_store_reg_to_symbol(a.e, t0, STATE, 0);

    a.label("done");
    abi::emit_frame_restore(a.e, STAT_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_script_identity(which)`, which boxes the selected identity word, or `false`
/// when it is negative, and returns the fresh `Mixed` cell.
fn emit_script_identity(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: getmyuid / getmygid / getmyinode / getlastmod ---");
    emitter.label_global("__rt_script_identity");
    abi::emit_frame_prologue(emitter, IDENTITY_FRAME);
    let mut a = Asm::new(emitter, "__rt_script_identity");
    let [t0, t1, ..] = a.t;
    let [tag, low, high] = a.boxed;
    let which = a.arg(0);
    a.store(which, I_WHICH);
    a.call("__rt_script_stat");
    a.load(t0, I_WHICH);
    a.shl(t0, 3);
    a.symbol(t1, IDENTITY);
    a.add(t1, t0);
    a.load_word(t0, t1, 0);
    a.bri(Cond::Lt, t0, 0, "false");
    a.mov(low, t0);
    a.li(high, 0);
    a.li(tag, TAG_INT);
    a.jmp("box");
    a.label("false");
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    a.label("box");
    elephc_memoir::values::mixed_boxing::emit_prepared(a.e);
    abi::emit_frame_restore(a.e, IDENTITY_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_get_current_user()`, which returns an owned string in the string result
/// registers: the name of the executable's owner, or `""`.
fn emit_get_current_user(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_current_user ---");
    emitter.label_global("__rt_get_current_user");
    abi::emit_frame_prologue(emitter, USER_FRAME);
    let target = emitter.target;
    let (getpwuid_r, strlen) = (target.extern_symbol("getpwuid_r"), target.extern_symbol("strlen"));
    let mut a = Asm::new(emitter, "__rt_get_current_user");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let [pointer, length] = a.text;
    a.call("__rt_script_stat");
    abi::emit_load_symbol_to_reg(a.e, t0, STATE, 0);
    a.bri(Cond::Ne, t0, STATE_FOUND, "empty");
    a.li(t0, 1024);
    a.store(t0, U_SIZE);

    a.label("lookup");
    native_words::emit_try_allocate_frame_bytes(a.e, U_SIZE, U_BUFFER);
    a.bri(Cond::Eq, ret, 0, "empty");
    let (uid, entry, buffer, buffer_size, found) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4));
    abi::emit_load_symbol_to_reg(a.e, uid, IDENTITY, SCRIPT_UID as usize * 8);
    a.area(entry, U_PASSWD);
    a.load(buffer, U_BUFFER);
    a.load(buffer_size, U_SIZE);
    a.area(found, U_ENTRY);
    a.call(&getpwuid_r);
    a.sign_extend(ret, 4);
    a.bri(Cond::Eq, ret, 0, "answered");
    a.bri(Cond::Ne, ret, ERANGE, "release");
    a.note("-- the entry did not fit: double the buffer, as php-src does --");
    native_words::emit_release_frame_vector(a.e, U_BUFFER);
    a.load(t0, U_SIZE);
    a.shl(t0, 1);
    a.store(t0, U_SIZE);
    a.jmp("lookup");

    a.label("answered");
    a.load(t0, U_ENTRY);
    a.bri(Cond::Eq, t0, 0, "release");
    a.note("-- copy pw_name, the first field of struct passwd on every target --");
    a.load_word(t0, t0, 0);
    a.store(t0, U_TEXT);
    let name = a.arg(0);
    a.mov(name, t0);
    a.call(&strlen);
    a.mov(length, ret);
    a.load(pointer, U_TEXT);
    a.call("__rt_str_persist");
    a.store(pointer, U_TEXT);
    a.store(length, U_TEXT_LEN);
    native_words::emit_release_frame_vector(a.e, U_BUFFER);
    a.load(pointer, U_TEXT);
    a.load(length, U_TEXT_LEN);
    a.jmp("done");

    a.label("release");
    native_words::emit_release_frame_vector(a.e, U_BUFFER);
    a.label("empty");
    a.area(pointer, U_PASSWD);
    a.li(length, 0);
    a.call("__rt_str_persist");
    a.label("done");
    abi::emit_frame_restore(a.e, USER_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_getrusage(mode)`, which returns a fresh `Mixed` cell: php-src's array, or
/// `false` when libc fails.
fn emit_getrusage(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: getrusage ---");
    emitter.label_global("__rt_getrusage");
    abi::emit_frame_prologue(emitter, RUSAGE_FRAME);
    let getrusage = emitter.target.extern_symbol("getrusage");
    let mut a = Asm::new(emitter, "__rt_getrusage");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let (who, usage) = (a.arg(0), a.arg(1));
    a.note("-- php-src reads the children for mode 1 and the process for anything else --");
    a.bri(Cond::Ne, who, 1, "self");
    a.li(who, RUSAGE_CHILDREN);
    a.jmp("read");
    a.label("self");
    a.li(who, 0);
    a.label("read");
    a.area(usage, R_USAGE);
    a.call(&getrusage);
    a.sign_extend(ret, 4);
    a.bri(Cond::Ne, ret, 0, "false");

    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 32);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, R_HASH);
    for (index, (key, offset, usec)) in RUSAGE_ENTRIES.iter().enumerate() {
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.area(low, R_USAGE);
        if *usec {
            a.li(t0, *offset as i64);
            a.load_le(low, low, t0, 4);
            a.sign_extend(low, 4);
        } else {
            a.load_word(low, low, *offset);
        }
        a.li(high, 0);
        a.li(tag, TAG_INT);
        let (hash, key_ptr, key_length) = (a.arg(0), a.arg(1), a.arg(2));
        a.load(hash, R_HASH);
        a.symbol(key_ptr, &rusage_key(index));
        a.li(key_length, key.len() as i64);
        a.call("__rt_hash_set");
        a.store(ret, R_HASH);
    }
    box_hash(&mut a, R_HASH, R_RESULT);
    a.jmp("done");

    a.label("false");
    box_bool(&mut a, false);
    a.label("done");
    abi::emit_frame_restore(a.e, RUSAGE_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_sys_getloadavg()`, which returns a fresh `Mixed` cell: the list of the three
/// averages, or `false` when libc answers -1.
fn emit_sys_getloadavg(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: sys_getloadavg ---");
    emitter.label_global("__rt_sys_getloadavg");
    abi::emit_frame_prologue(emitter, LOAD_FRAME);
    let getloadavg = emitter.target.extern_symbol("getloadavg");
    let mut a = Asm::new(emitter, "__rt_sys_getloadavg");
    let ret = a.ret;
    let (loads, count) = (a.arg(0), a.arg(1));
    a.area(loads, L_LOADS);
    a.li(count, 3);
    a.call(&getloadavg);
    a.sign_extend(ret, 4);
    a.bri(Cond::Eq, ret, -1, "false");

    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, R_HASH);
    for index in 0..3usize {
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.area(low, L_LOADS);
        a.load_word(low, low, index * 8);
        a.li(high, 0);
        a.li(tag, TAG_FLOAT);
        let (hash, key, key_marker) = (a.arg(0), a.arg(1), a.arg(2));
        a.load(hash, R_HASH);
        a.li(key, index as i64);
        a.li(key_marker, -1);
        a.call("__rt_hash_set");
        a.store(ret, R_HASH);
    }
    box_hash(&mut a, R_HASH, R_RESULT);
    a.jmp("done");

    a.label("false");
    box_bool(&mut a, false);
    a.label("done");
    abi::emit_frame_restore(a.e, LOAD_FRAME);
    abi::emit_return(a.e);
}

/// Boxes the hash in slot `hash` into a fresh `Mixed` cell left in the result register; the
/// box takes its own reference, so the builder's is dropped.
pub(super) fn box_hash(a: &mut Asm<'_>, hash: usize, result: usize) {
    let [tag, low, high] = a.boxed;
    let ret = a.ret;
    a.load(low, hash);
    a.li(high, 0);
    a.li(tag, TAG_HASH);
    elephc_memoir::values::mixed_boxing::emit_prepared(a.e);
    a.store(ret, result);
    a.load(ret, hash);
    a.call("__rt_decref_hash");
    a.load(ret, result);
}

/// Boxes `value` into a fresh `Mixed` cell left in the result register.
pub(super) fn box_bool(a: &mut Asm<'_>, value: bool) {
    let [tag, low, high] = a.boxed;
    a.li(low, i64::from(value));
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    elephc_memoir::values::mixed_boxing::emit_prepared(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the helpers are emitted on every supported target with the libc calls they
    /// need: dyld's path on Apple targets, procfs on Linux.
    #[test]
    fn process_info_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_process_info(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_script_stat:",
                "__rt_script_identity:",
                "__rt_get_current_user:",
                "__rt_getrusage:",
                "__rt_sys_getloadavg:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in ["stat", "getuid", "getgid", "getpwuid_r", "getrusage", "getloadavg", "__rt_hash_set"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            for (symbol, count) in [("malloc", 1), ("free", 3), ("__rt_mixed_from_value", 5)] {
                let name_in_asm = if symbol.starts_with("__rt") {
                    symbol.to_string()
                } else {
                    target.extern_symbol(symbol)
                };
                let calls = assembly.lines().filter(|line| {
                    let mut parts = line.split_whitespace();
                    matches!(parts.next(), Some("call" | "bl")) && parts.next() == Some(name_in_asm.as_str())
                }).count();
                assert_eq!(calls, count, "{name}: {symbol}");
            }
            let apple = target.platform == Platform::MacOS;
            assert_eq!(assembly.contains("_NSGetExecutablePath"), apple, "{name}");
            assert_eq!(assembly.contains("realpath"), apple, "{name}");
            assert_eq!(assembly.contains("readlink") && assembly.contains(PROC_EXE), !apple, "{name}");
        }
    }

    /// Verifies the `struct stat` offsets of the three layouts the targets use.
    #[test]
    fn stat_offsets_follow_each_layout() {
        let offsets = |name: &str| stat_offsets(Target::parse(name).expect("supported target"));
        assert_eq!(offsets("linux-x86_64"), (8, 28, 32, 88));
        assert_eq!(offsets("linux-aarch64"), (8, 24, 28, 88));
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            assert_eq!(offsets(name), (8, 16, 20, 48), "{name}");
        }
    }

    /// Verifies every frame keeps the stack 16-byte aligned for the libc and runtime calls
    /// it makes, and that each C buffer fits below the slots that precede it. The
    /// `getrusage()` frame used to be 184 bytes, which left the stack 8 bytes off.
    #[test]
    fn frames_keep_the_stack_aligned() {
        for (name, size) in [
            ("stat", STAT_FRAME),
            ("identity", IDENTITY_FRAME),
            ("user", USER_FRAME),
            ("rusage", RUSAGE_FRAME),
            ("loadavg", LOAD_FRAME),
        ] {
            assert_eq!(size % 16, 0, "{name} frame is {size} bytes");
        }
        // `struct stat` is at most 144 bytes, `struct rusage` 144 and the averages 24.
        assert!(S_STAT - 144 >= S_CAPACITY);
        assert!(S_PATH - PATH_CAPACITY >= S_STAT && S_REAL - PATH_CAPACITY >= S_PATH);
        assert!(R_USAGE - 144 >= R_RESULT);
        assert!(L_LOADS - 24 >= R_RESULT);
        assert!(U_PASSWD - 80 >= U_TEXT_LEN);
    }

    /// Verifies the keys keep php-src's order and every field fits `struct rusage`.
    #[test]
    fn rusage_entries_follow_php_src() {
        let keys: Vec<&str> = RUSAGE_ENTRIES.iter().map(|(key, _, _)| *key).collect();
        assert_eq!(keys.first(), Some(&"ru_oublock"));
        assert_eq!(keys.last(), Some(&"ru_stime.tv_sec"));
        assert!(RUSAGE_ENTRIES.iter().all(|(_, offset, _)| offset + 8 <= 144));
        let mut out = String::new();
        emit_process_info_data(&mut out, Target::parse("linux-x86_64").expect("supported target"));
        assert!(out.contains(".asciz \"/proc/self/exe\""));
        assert!(out.contains(".ascii \"ru_utime.tv_usec\""));
    }
}

//! Purpose:
//! Emits the runtime behind ext/standard's locale queries: `__rt_nl_langinfo` for
//! `nl_langinfo()` and `__rt_localeconv` for `localeconv()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::locale_info`.
//!
//! Key details:
//! - `nl_langinfo()` accepts exactly the items PHP built for the target's libc defines
//!   (`elephc_builtin_contract::langinfo_valid_items()`): glibc's items on Linux, Apple's
//!   0 to 56 elsewhere. Any other number warns `nl_langinfo(): Item 'N' is not valid` and
//!   answers `false`, as php-src's `switch` does, before libc is asked.
//! - libc's answer is copied: `__rt_mixed_from_value` persists the string it boxes, so a later
//!   `setlocale()` cannot change a value the program holds. A NULL answer is `false`.
//! - `localeconv()` reads the `struct lconv` libc returns. glibc and Apple's libc lay out the
//!   fields PHP reads the same way: ten `char *` from offset 0 to 72, then eight `char` from
//!   offset 80. php-src adds the eight strings, the eight numbers, then `grouping` and
//!   `mon_grouping` as lists of their bytes up to the terminating NUL.
//! - `char` is unsigned only on Linux AArch64, so a C-locale `CHAR_MAX` reads 255 there and 127
//!   elsewhere, as PHP built on each platform reports.
//! - Every frame size is a multiple of 16 and counts the saved frame pair, so a slot lies at
//!   most `size - 16` bytes below the frame pointer.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::{Arch, Platform, Target}};

use super::process_info::{box_bool, box_hash, HASH_VALUE_MIXED, TAG_INT};

const TAG_STRING: i64 = 1;
const TAG_HASH: i64 = 5;
/// The key length `__rt_hash_set` reads as "the key is an integer".
const INT_KEY: i64 = -1;

/// The text before the item number of `nl_langinfo()`'s warning.
const WARN_HEAD: &str = "_rt_nl_langinfo_warn_head";
const WARN_HEAD_TEXT: &str = "Warning: nl_langinfo(): Item '";
/// The text after the item number, which finishes the warning.
const WARN_TAIL: &str = "_rt_nl_langinfo_warn_tail";
const WARN_TAIL_TEXT: &str = "' is not valid";

/// The `struct lconv` strings php-src adds, in its order, with their byte offsets.
const STRING_FIELDS: [(&str, usize); 8] = [
    ("decimal_point", 0),
    ("thousands_sep", 8),
    ("int_curr_symbol", 24),
    ("currency_symbol", 32),
    ("mon_decimal_point", 40),
    ("mon_thousands_sep", 48),
    ("positive_sign", 64),
    ("negative_sign", 72),
];

/// The `struct lconv` numbers php-src adds, in its order, with their byte offsets.
const CHAR_FIELDS: [(&str, usize); 8] = [
    ("int_frac_digits", 80),
    ("frac_digits", 81),
    ("p_cs_precedes", 82),
    ("p_sep_by_space", 83),
    ("n_cs_precedes", 84),
    ("n_sep_by_space", 85),
    ("p_sign_posn", 86),
    ("n_sign_posn", 87),
];

/// The `struct lconv` grouping strings php-src adds last, as lists of their bytes.
const GROUPING_FIELDS: [(&str, usize); 2] = [("grouping", 16), ("mon_grouping", 56)];

// `__rt_nl_langinfo`: the item, libc's answer, and the 21-byte window `__rt_itoa_into` writes,
// which grows upward from 40 bytes below the frame pointer and so ends below the two slots.
const N_ITEM: usize = 8;
const N_TEXT: usize = 16;
const N_DIGITS: usize = 40;
const DIGITS_LEN: usize = 21;
const LANGINFO_FRAME: usize = 64;

// `__rt_localeconv`: libc's structure, the hash, the boxed result, the list being built, the
// byte index, and the grouping string being read.
const C_LCONV: usize = 8;
const C_HASH: usize = 16;
const C_RESULT: usize = 24;
const C_LIST: usize = 32;
const C_INDEX: usize = 40;
const C_FIELD: usize = 48;
const LOCALECONV_FRAME: usize = 64;

/// Emits `__rt_nl_langinfo` and `__rt_localeconv`.
pub fn emit_locale_info(emitter: &mut Emitter) {
    assert!(N_DIGITS - DIGITS_LEN >= N_TEXT && N_DIGITS <= LANGINFO_FRAME - 16);
    assert!(C_FIELD <= LOCALECONV_FRAME - 16);
    emit_nl_langinfo(emitter);
    emit_localeconv(emitter);
}

/// Emits the warning texts and the `localeconv()` keys.
pub(crate) fn emit_locale_info_data(out: &mut String, _target: Target) {
    out.push_str(&format!(".globl {WARN_HEAD}\n{WARN_HEAD}:\n    .ascii \"{WARN_HEAD_TEXT}\"\n"));
    out.push_str(&format!(".globl {WARN_TAIL}\n{WARN_TAIL}:\n    .ascii \"{WARN_TAIL_TEXT}\\n\"\n"));
    for (key, _) in keys() {
        let symbol = localeconv_key(key);
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{key}\"\n"));
    }
}

/// Returns every `localeconv()` key with its field offset, in php-src's order.
fn keys() -> impl Iterator<Item = (&'static str, usize)> {
    STRING_FIELDS.into_iter().chain(CHAR_FIELDS).chain(GROUPING_FIELDS)
}

/// Returns the data symbol of the `localeconv()` key `key`.
fn localeconv_key(key: &str) -> String {
    format!("_rt_localeconv_key_{key}")
}

/// Returns whether a C `char` is signed on `target`: everywhere but Linux AArch64.
fn char_is_signed(target: Target) -> bool {
    !(target.platform == Platform::Linux && target.arch == Arch::AArch64)
}

/// Returns the `nl_langinfo()` items `target`'s libc defines, as inclusive ranges.
fn valid_item_ranges(target: Target) -> Vec<(i64, i64)> {
    let apple = target.platform == Platform::MacOS;
    let mut ranges: Vec<(i64, i64)> = Vec::new();
    for item in elephc_builtin_contract::langinfo_valid_items(apple) {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == item => *last = item,
            _ => ranges.push((item, item)),
        }
    }
    ranges
}

/// Emits `__rt_nl_langinfo(item)`, which returns a fresh `Mixed` cell: a copy of libc's
/// answer, or `false` for an item the target's libc does not define (after php-src's warning)
/// and for a NULL answer.
fn emit_nl_langinfo(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: nl_langinfo ---");
    emitter.label_global("__rt_nl_langinfo");
    abi::emit_frame_prologue(emitter, LANGINFO_FRAME);
    let target = emitter.target;
    let (nl_langinfo, strlen) = (target.extern_symbol("nl_langinfo"), target.extern_symbol("strlen"));
    let mut a = Asm::new(emitter, "__rt_nl_langinfo");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let item = a.arg(0);
    a.store(item, N_ITEM);
    a.note("-- accept only the items php defines for this libc --");
    for (index, (low, high)) in valid_item_ranges(target).into_iter().enumerate() {
        let next = format!("range_{index}");
        a.li(t0, low);
        a.br(Cond::Lt, item, t0, &next);
        a.li(t0, high);
        a.br(Cond::Le, item, t0, "valid");
        a.label(&next);
    }

    a.note("-- php-src warns with the item number and answers false --");
    let [message, message_len] = a.message;
    a.symbol(message, WARN_HEAD);
    a.li(message_len, WARN_HEAD_TEXT.len() as i64);
    a.call("__rt_diag_warning_fragment");
    let (value, window) = (a.arg(0), a.arg(1));
    a.load(value, N_ITEM);
    a.area(window, N_DIGITS);
    a.call("__rt_itoa_into");
    let (digits, digits_len) = match a.e.target.arch {
        Arch::AArch64 => ("x0", "x1"),
        Arch::X86_64 => ("rax", "rdx"),
    };
    let [message, message_len] = a.message;
    a.mov(message_len, digits_len);
    a.mov(message, digits);
    a.call("__rt_diag_warning_fragment");
    let [message, message_len] = a.message;
    a.symbol(message, WARN_TAIL);
    a.li(message_len, WARN_TAIL_TEXT.len() as i64 + 1);
    a.call("__rt_diag_warning");
    a.jmp("false");

    a.label("valid");
    a.note("-- ask libc, then box a copy of its answer --");
    let item = a.arg(0);
    a.load(item, N_ITEM);
    a.call(&nl_langinfo);
    a.bri(Cond::Eq, ret, 0, "false");
    a.store(ret, N_TEXT);
    let text = a.arg(0);
    a.mov(text, ret);
    a.call(&strlen);
    let [tag, low, high] = a.boxed;
    a.mov(high, ret);
    a.load(low, N_TEXT);
    a.li(tag, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.jmp("done");

    a.label("false");
    box_bool(&mut a, false);
    a.label("done");
    abi::emit_frame_restore(a.e, LANGINFO_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_localeconv()`, which returns a fresh `Mixed` cell holding php-src's array of
/// the current locale's numeric and monetary formatting.
fn emit_localeconv(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: localeconv ---");
    emitter.label_global("__rt_localeconv");
    abi::emit_frame_prologue(emitter, LOCALECONV_FRAME);
    let target = emitter.target;
    let (localeconv, strlen) = (target.extern_symbol("localeconv"), target.extern_symbol("strlen"));
    let signed = char_is_signed(target);
    let mut a = Asm::new(emitter, "__rt_localeconv");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    a.call(&localeconv);
    a.store(ret, C_LCONV);
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 32);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, C_HASH);

    a.note("-- the eight strings, each copied into the array --");
    for (key, offset) in STRING_FIELDS {
        a.load(t0, C_LCONV);
        a.load_word(t0, t0, offset);
        a.store(t0, C_FIELD);
        let text = a.arg(0);
        a.mov(text, t0);
        a.call(&strlen);
        let [pointer, length] = a.text;
        a.mov(length, ret);
        a.load(pointer, C_FIELD);
        a.call("__rt_str_persist");
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.mov(low, pointer);
        a.mov(high, length);
        a.li(tag, TAG_STRING);
        set_entry(&mut a, key);
    }

    a.note("-- the eight numbers, read as the target's C char --");
    for (key, offset) in CHAR_FIELDS {
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.load(t0, C_LCONV);
        a.li(t1, offset as i64);
        a.ldrb(low, t0, t1);
        if signed {
            a.sign_extend(low, 1);
        }
        a.li(high, 0);
        a.li(tag, TAG_INT);
        set_entry(&mut a, key);
    }

    for (key, offset) in GROUPING_FIELDS {
        a.note("-- a grouping string becomes the list of its bytes up to the NUL --");
        let (capacity, value_type) = (a.arg(0), a.arg(1));
        a.li(capacity, 4);
        a.li(value_type, HASH_VALUE_MIXED);
        a.call("__rt_hash_new");
        a.store(ret, C_LIST);
        a.load(t0, C_LCONV);
        a.load_word(t0, t0, offset);
        a.store(t0, C_FIELD);
        a.li(t0, 0);
        a.store(t0, C_INDEX);
        let (next, done) = (format!("{key}_next"), format!("{key}_done"));
        a.label(&next);
        a.load(t0, C_FIELD);
        a.load(t1, C_INDEX);
        a.ldrb(t2, t0, t1);
        a.bri(Cond::Eq, t2, 0, &done);
        if signed {
            a.sign_extend(t2, 1);
        }
        let (list, index, key_marker, low, high, tag) =
            (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
        a.mov(low, t2);
        a.li(high, 0);
        a.li(tag, TAG_INT);
        a.load(list, C_LIST);
        a.load(index, C_INDEX);
        a.li(key_marker, INT_KEY);
        a.call("__rt_hash_set");
        a.store(ret, C_LIST);
        a.load(t0, C_INDEX);
        a.addi(t0, 1);
        a.store(t0, C_INDEX);
        a.jmp(&next);
        a.label(&done);
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.load(low, C_LIST);
        a.li(high, 0);
        a.li(tag, TAG_HASH);
        set_entry(&mut a, key);
    }

    box_hash(&mut a, C_HASH, C_RESULT);
    abi::emit_frame_restore(a.e, LOCALECONV_FRAME);
    abi::emit_return(a.e);
}

/// Stores the value already in the fourth to sixth argument registers under `key` in the
/// result hash, which takes the value's ownership.
fn set_entry(a: &mut Asm<'_>, key: &str) {
    let (hash, key_ptr, key_length) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(hash, C_HASH);
    a.symbol(key_ptr, &localeconv_key(key));
    a.li(key_length, key.len() as i64);
    a.call("__rt_hash_set");
    let ret = a.ret;
    a.store(ret, C_HASH);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies both helpers are emitted on every supported target with the libc calls they
    /// make, and that only Linux AArch64 reads a C char as unsigned.
    #[test]
    fn locale_info_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_locale_info(&mut emitter);
            let assembly = emitter.output();
            for needle in [
                "__rt_nl_langinfo:",
                "__rt_localeconv:",
                "nl_langinfo",
                "localeconv",
                "strlen",
                "__rt_itoa_into",
                "__rt_diag_warning_fragment",
                "__rt_hash_set",
                "__rt_str_persist",
                "__rt_mixed_from_value",
            ] {
                assert!(assembly.contains(needle), "{name}: {needle}");
            }
            let sign_extends = assembly.contains("sxtb") || assembly.contains("movsx ");
            assert_eq!(sign_extends, name != "linux-aarch64", "{name}");
        }
    }

    /// Verifies the accepted items: glibc's five ranges, Apple's 0 to 56.
    #[test]
    fn valid_items_follow_each_libc() {
        let ranges = |name: &str| valid_item_ranges(Target::parse(name).expect("supported target"));
        assert_eq!(
            ranges("linux-x86_64"),
            vec![(14, 14), (65_536, 65_538), (131_072, 131_121), (262_144, 262_159), (327_680, 327_683)]
        );
        assert_eq!(ranges("linux-aarch64"), ranges("linux-x86_64"));
        assert_eq!(ranges("macos-aarch64"), vec![(0, 56)]);
        assert_eq!(ranges("ios-arm64"), vec![(0, 56)]);
    }

    /// Verifies the data section spells every key and both halves of the warning.
    #[test]
    fn locale_info_data_has_the_keys_and_the_warning() {
        let mut out = String::new();
        emit_locale_info_data(&mut out, Target::parse("linux-x86_64").expect("supported target"));
        assert_eq!(keys().count(), 18);
        for (key, _) in keys() {
            assert!(out.contains(&format!("{}:\n    .ascii \"{key}\"", localeconv_key(key))), "{key}");
        }
        assert!(out.contains("Warning: nl_langinfo(): Item '"));
        assert!(out.contains("' is not valid\\n"));
    }
}

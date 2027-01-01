//! Purpose:
//! Converts a borrowed POSIX user record to a PHP array or false.
//!
//! Called from:
//! - Native lowering for the POSIX user lookup builtins.
//!
//! Key details:
//! - PHP strings own copies of the record's bytes. The caller releases the bridge record.

use super::process_info::{box_bool, box_hash, HASH_VALUE_MIXED, TAG_INT};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};
use elephc_pcntl::{posix_user_text_offsets, PosixUserRecord};

/// Record fields in PHP array insertion order; numbers use byte offsets, strings use indices.
const FIELDS: &[(&str, Field)] = &[
    ("name", Field::Text(0)),
    ("passwd", Field::Text(1)),
    ("uid", Field::Number(std::mem::offset_of!(PosixUserRecord, uid))),
    ("gid", Field::Number(std::mem::offset_of!(PosixUserRecord, gid))),
    ("gecos", Field::Text(2)),
    ("dir", Field::Text(3)),
    ("shell", Field::Text(4)),
];

enum Field {
    Text(usize),
    Number(usize),
}

// Asm slots are offsets below the frame pointer. Offset zero is the saved frame.
const RECORD: usize = 8;
const HASH: usize = 16;
const RESULT: usize = 24;
const FRAME: usize = 48;
const TAG_STRING: i64 = 1;

/// Emits the PHP record keys in the runtime's fixed data section.
pub(crate) fn emit_posix_user_data(out: &mut String) {
    for (name, _) in FIELDS {
        out.push_str(&format!(".globl _rt_posix_user_{name}\n_rt_posix_user_{name}:\n    .ascii \"{name}\"\n"));
    }
}

/// Emits the array builder, which accepts null and boxes both return paths.
pub(crate) fn emit_posix_user_array(emitter: &mut Emitter) {
    const LABEL: &str = "__rt_posix_user_array";
    emitter.label_global(LABEL);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, LABEL);
    let ret = a.ret;
    let input = a.arg(0);
    a.bri(Cond::Eq, input, 0, "false");
    a.store(input, RECORD);
    let (capacity, kind) = (a.arg(0), a.arg(1));
    a.li(capacity, 16);
    a.li(kind, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, HASH);
    for (name, field) in FIELDS {
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        let base = a.t[2];
        a.load(base, RECORD);
        match *field {
            Field::Text(index) => {
                let (offset, len_offset) = posix_user_text_offsets(index);
                let [pointer, length] = a.text;
                a.load_word(pointer, base, offset);
                a.load_word(length, base, len_offset);
                a.call("__rt_str_persist");
                a.mov(low, pointer);
                a.mov(high, length);
                a.li(tag, TAG_STRING);
            }
            Field::Number(offset) => {
                a.load_word(low, base, offset);
                a.li(high, 0);
                a.li(tag, TAG_INT);
            }
        }
        let (hash, key, len) = (a.arg(0), a.arg(1), a.arg(2));
        a.load(hash, HASH);
        a.symbol(key, &format!("_rt_posix_user_{name}"));
        a.li(len, name.len() as i64);
        a.call("__rt_hash_set");
        a.store(ret, HASH);
    }
    box_hash(&mut a, HASH, RESULT);
    a.jmp("done");
    a.label("false");
    box_bool(&mut a, false);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

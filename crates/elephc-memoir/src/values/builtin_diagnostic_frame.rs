//! Purpose:
//! Owns the native diagnostic snapshot associated with a builtin Throwable.
//!
//! Called from:
//! - Builtin error emitters, the uncaught report, and native object retirement.
//!
//! Key details:
//! - Location and name pointers are borrowed. The exact Throwable identity
//!   gates reads, and retirement invalidates the snapshot before address reuse.

use crate::{Arch, Emitter, data::{DataTarget, StaticStorage}};

/// One word of the builtin diagnostic snapshot.
#[derive(Clone, Copy)]
pub enum Field {
    /// Marks published metadata as available.
    Valid,
    /// Borrows the Throwable identity while that object is live.
    Owner,
    /// Borrows the builtin name bytes.
    NamePointer,
    /// Stores the length of the builtin name.
    NameLength,
    /// Stores the captured call-site line.
    Line,
    /// Borrows the class name bytes.
    ClassPointer,
    /// Stores the length of the class name.
    ClassLength,
    /// Borrows the call-site filename bytes.
    FilePointer,
    /// Stores the length of the filename.
    FileLength,
}

impl Field {
    /// Selects the authoritative word and symbol of the native snapshot.
    fn storage(self) -> StaticStorage {
        let symbol = match self {
            Self::Valid => "_uncaught_internal_frame_valid",
            Self::Owner => "_uncaught_internal_frame_owner",
            Self::NamePointer => "_uncaught_internal_frame_name_ptr",
            Self::NameLength => "_uncaught_internal_frame_name_len",
            Self::Line => "_uncaught_internal_frame_line",
            Self::ClassPointer => "_uncaught_internal_frame_class_ptr",
            Self::ClassLength => "_uncaught_internal_frame_class_len",
            Self::FilePointer => "_uncaught_internal_frame_file_ptr",
            Self::FileLength => "_uncaught_internal_frame_file_len",
        };
        StaticStorage { symbol, bytes: 8 }
    }

    /// Loads a borrowed diagnostic word.
    pub fn emit_load(self, emitter: &mut impl Emitter, destination: &str) {
        emitter.emit_load_symbol_to_reg(destination, self.storage().symbol, 0);
    }

    /// Addresses a diagnostic word for a caller-selected load instruction.
    fn emit_address(self, emitter: &mut impl Emitter, destination: &str) {
        self.storage().emit_address(emitter, destination);
    }

    /// Publishes a word in the current snapshot.
    fn emit_store(self, emitter: &mut impl Emitter, source: &str) {
        emitter.emit_store_reg_to_symbol(source, self.storage().symbol, 0);
    }
}

/// Declares the complete borrowed diagnostic snapshot.
pub fn append_data(out: &mut String, target: &impl DataTarget) {
    use Field::*;
    for field in [Valid, Owner, NamePointer, NameLength, Line, ClassPointer, ClassLength, FilePointer, FileLength] {
        field.storage().append(out, target);
    }
}

/// Captures the host's call site and the builtin and class names for a forthcoming Throwable.
pub fn emit_snapshot(
    emitter: &mut impl Emitter, site: [&str; 3], name: (&str, usize), class: (&str, &str),
) {
    use Field::*;
    let scratch = match emitter.arch() { Arch::AArch64 => "x9", Arch::X86_64 => "r10" };
    for (field, source) in [FilePointer, FileLength, Line].into_iter().zip(site) {
        emitter.emit_load_symbol_to_reg(scratch, source, 0);
        field.emit_store(emitter, scratch);
    }
    emitter.emit_symbol_address(scratch, name.0);
    NamePointer.emit_store(emitter, scratch);
    emitter.emit_load_int_immediate(scratch, name.1 as i64);
    NameLength.emit_store(emitter, scratch);
    ClassPointer.emit_store(emitter, class.0);
    ClassLength.emit_store(emitter, class.1);
    emitter.emit_load_int_immediate(scratch, 1);
    Valid.emit_store(emitter, scratch);
}

/// Associates the borrowed snapshot with the completed Throwable.
pub fn emit_associate(emitter: &mut impl Emitter, throwable: &str) {
    Field::Owner.emit_store(emitter, throwable);
}

/// Skips the snapshot if its owner differs from the active Throwable or its metadata expired.
pub fn emit_branch_if_unavailable(emitter: &mut impl Emitter, skip: &str) {
    use crate::exception_state::ACTIVE_EXCEPTION;
    match emitter.arch() {
        Arch::AArch64 => {
            Field::Valid.emit_load(emitter, "x10");
            emitter.instruction(&format!("cbz x10, {skip}"));                   // skip if no diagnostic snapshot is pending
            Field::Owner.emit_load(emitter, "x10");
            ACTIVE_EXCEPTION.emit_load(emitter, "x11");
            emitter.instruction("cmp x11, x10");                                // compare the escaping and recorded Throwable identities
            emitter.instruction(&format!("b.ne {skip}"));                       // skip if another exception is escaping
        }
        Arch::X86_64 => {
            Field::Valid.emit_load(emitter, "r10");
            emitter.instruction("test r10, r10");                               // check if a diagnostic snapshot is pending
            emitter.instruction(&format!("jz {skip}"));                         // skip if no diagnostic snapshot is pending
            Field::Owner.emit_load(emitter, "r10");
            ACTIVE_EXCEPTION.emit_load(emitter, "r11");
            emitter.instruction("cmp r11, r10");                                // compare the escaping and recorded Throwable identities
            emitter.instruction(&format!("jne {skip}"));                        // skip if another exception is escaping
        }
    }
}

/// Invalidates a frame before its borrowed Throwable address is available for reuse.
pub(super) fn emit_retire(emitter: &mut impl Emitter) {
    let done = "__rt_object_free_deep_no_internal_frame";
    match emitter.arch() {
        Arch::AArch64 => {
            Field::Owner.emit_load(emitter, "x10");
            emitter.instruction("cmp x0, x10");                                 // compare the retiring object with the diagnostic owner
            emitter.instruction(&format!("b.ne {done}"));                       // unrelated objects must leave the frame available
        }
        Arch::X86_64 => {
            Field::Owner.emit_address(emitter, "r10");
            emitter.instruction("cmp rax, QWORD PTR [r10]");                    // compare the retiring object with the diagnostic owner
            emitter.instruction(&format!("jne {done}"));                        // unrelated objects must leave the frame available
        }
    }
    emitter.emit_store_zero_to_symbol(Field::Valid.storage().symbol, 0);
    emitter.label(done);
}

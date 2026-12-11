//! Purpose:
//! Transfers an owned replacement payload into existing Mixed storage.
//!
//! Called from:
//! - Native writeback through eval references and AOT assignment into a live Mixed cell.
//!
//! Key details:
//! - The caller selects whether this path must retire the previous child owner.

use crate::{Arch, Emitter, ValueTag, cleanup::NativeOwnerRelease};

/// Finds the payload and original-cell words of one 32-byte eval staging slot.
pub const fn argument_slot_offsets(reverse_index: usize) -> (usize, usize) {
    let payload = reverse_index * 32;
    (payload, payload + 16)
}

/// Native representation of a typed eval reference argument.
#[derive(Clone, Copy)]
pub enum ArgumentStorage {
    /// Integer in the native result register.
    Int,
    /// Boolean in the native result register.
    Bool,
    /// Floating-point result register.
    Float,
    /// String pointer and length in the native result pair.
    String,
    /// Scalar payload and tag in the native result pair.
    TaggedScalar,
    /// Managed payload pointer and the function that retires it.
    Refcounted(NativeOwnerRelease),
}

/// Staged raw and original-cell words for one eval argument writeback.
pub struct ArgumentWriteback {
    raw: usize,
    original: usize,
    index: usize,
}

impl ArgumentWriteback {
    /// Selects the two stack words in the current native frame.
    pub const fn new(raw: usize, original: usize, index: usize) -> Self {
        Self { raw, original, index }
    }

    /// Acquires the activation's independent lease before passing a boxed cell by reference.
    pub fn emit_acquire_mixed(&self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), self.raw);
        emitter.emit_call_label("__rt_incref");
    }

    /// Releases the activation lease or transfers a legacy replacement into the destination.
    pub fn emit_mixed(&self, emitter: &mut impl Emitter, prefix: &str) {
        let unchanged = self.label(emitter.arch(), prefix, "unchanged");
        let done = self.label(emitter.arch(), prefix, "done");
        let result = emitter.int_result_reg();
        let (target, replacement, compare, branch) = writeback_registers(emitter.arch());
        emitter.emit_load_temporary_stack_slot(result, self.original);
        emitter.emit_call_label("__rt_reference_is");
        emitter.emit_branch_if_int_result_nonzero(&unchanged);
        emitter.emit_load_temporary_stack_slot(target, self.original);
        emitter.emit_load_temporary_stack_slot(replacement, self.raw);
        emitter.instruction(compare);                                           // detect an unchanged Mixed owner
        emitter.instruction(&format!("{branch} {unchanged}"));                  // only legacy replacement must copy back
        emit_replace(emitter, prefix, self.index, target, replacement);
        emitter.emit_jump(&done);
        emitter.label(&unchanged);
        self.emit_release_raw(emitter, NativeOwnerRelease::Boxed);
        emitter.label(&done);
    }

    /// Commits typed writeback. The caller boxes the loaded value using its PHP type.
    pub fn emit_typed<E: Emitter>(
        &self, emitter: &mut E, prefix: &str, storage: ArgumentStorage, raw_owned: bool,
        box_value: impl FnOnce(&mut E),
    ) {
        let done = self.label(emitter.arch(), prefix, "typed_done");
        if let ArgumentStorage::Refcounted(release) = storage {
            let changed = self.label(emitter.arch(), prefix, "typed_changed");
            let unchanged = self.label(emitter.arch(), prefix, "typed_unchanged");
            self.emit_branch_on_argument_change(emitter, &changed, &unchanged);
            emitter.label(&changed);
            self.emit_box_and_replace(emitter, prefix, storage, raw_owned, box_value);
            self.emit_release_raw(emitter, release);
            emitter.emit_jump(&done);
            emitter.label(&unchanged);
            if raw_owned {
                self.emit_release_raw(emitter, release);
            }
        } else {
            if let Some(tag) = storage.scalar_tag() {
                self.emit_skip_unchanged_scalar(emitter, tag, &done);
            }
            self.emit_box_and_replace(emitter, prefix, storage, true, box_value);
            if matches!(storage, ArgumentStorage::String) {
                self.emit_release_raw(emitter, NativeOwnerRelease::String);
            }
        }
        emitter.label(&done);
    }

    /// Boxes the staged value and installs it after the required old-owner retirement.
    fn emit_box_and_replace<E: Emitter>(
        &self, emitter: &mut E, prefix: &str, storage: ArgumentStorage, retire_previous: bool,
        box_value: impl FnOnce(&mut E),
    ) {
        storage.emit_load(emitter, self.raw);
        box_value(emitter);
        let (target, replacement, _, _) = writeback_registers(emitter.arch());
        emitter.emit_reg_move(replacement, emitter.int_result_reg());
        emitter.emit_load_temporary_stack_slot(target, self.original);
        if retire_previous {
            emit_replace(emitter, prefix, self.index, target, replacement);
        } else {
            emit_replace_retired(emitter, target, replacement);
        }
    }

    /// Skips scalar replacement only when both the existing tag and word match.
    fn emit_skip_unchanged_scalar(&self, emitter: &mut impl Emitter, tag: ValueTag, done: &str) {
        let changed = format!("{done}_changed");
        let (target, replacement, _, same) = writeback_registers(emitter.arch());
        let (previous, compare, different) = match emitter.arch() {
            Arch::AArch64 => ("x11", "cmp x10, x11", "b.ne"),
            Arch::X86_64 => ("r9", "cmp r11, r9", "jne"),
        };
        emitter.emit_load_temporary_stack_slot(target, self.original);
        emitter.emit_load_temporary_stack_slot(replacement, self.raw);
        crate::layout::emit_load_mixed_tag(emitter, previous, target);
        crate::emit_compare_value_tag(emitter, previous, tag);
        emitter.instruction(&format!("{different} {changed}"));                 // a tag change always requires replacement
        crate::layout::emit_load_mixed_low(emitter, previous, target);
        emitter.instruction(compare);                                           // compare the staged scalar with the existing payload
        emitter.instruction(&format!("{same} {done}"));                         // keep the existing box when both words match
        emitter.label(&changed);
    }

    /// Releases the temporary owner currently occupying the raw argument word.
    fn emit_release_raw(&self, emitter: &mut impl Emitter, release: NativeOwnerRelease) {
        emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), self.raw);
        emitter.emit_call_label(release.entry());
    }

    /// Builds the native labels for this reference argument and architecture.
    fn label(&self, arch: Arch, prefix: &str, tail: &str) -> String {
        let suffix = if arch == Arch::X86_64 { "_x" } else { "" };
        format!("{prefix}_ref_{}_{tail}{suffix}", self.index)
    }

    /// Compares the staged pointer to the original cell's current payload.
    fn emit_branch_on_argument_change(
        &self, emitter: &mut impl Emitter, changed: &str, unchanged: &str,
    ) {
        let (cell, candidate, previous, compare, difference, jump) = match emitter.arch() {
            Arch::AArch64 => ("x9", "x10", "x11", "cmp x10, x11", "b.ne", "b"),
            Arch::X86_64 => ("r10", "r11", "r9", "cmp r11, r9", "jne", "jmp"),
        };
        emitter.emit_load_temporary_stack_slot(cell, self.original);
        emitter.emit_load_temporary_stack_slot(candidate, self.raw);
        emitter.emit_load_from_address(previous, cell, 8);
        emitter.instruction(compare);                                           // compare the staged pointer to the current payload
        emitter.instruction(&format!("{difference} {changed}"));                // the raw slot now owns a different pointer
        emitter.instruction(&format!("{jump} {unchanged}"));                    // both slots still refer to the same payload
    }
}

impl ArgumentStorage {
    /// Identifies the scalar tags whose complete payload occupies one machine word.
    fn scalar_tag(self) -> Option<ValueTag> {
        match self {
            Self::Int => Some(ValueTag::INT),
            Self::Bool => Some(ValueTag::BOOL),
            Self::Float => Some(ValueTag::FLOAT),
            _ => None,
        }
    }

    /// Reloads the staged value into the canonical result registers for its storage shape.
    fn emit_load(self, emitter: &mut impl Emitter, offset: usize) {
        let result = emitter.int_result_reg();
        let (low, high) = match self {
            Self::String => {
                let (low, high) = emitter.string_result_regs();
                (low, Some(high))
            }
            Self::TaggedScalar => (result, Some(match emitter.arch() {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdx",
            })),
            Self::Float => (emitter.float_result_reg(), None),
            _ => (result, None),
        };
        emitter.emit_load_temporary_stack_slot(low, offset);
        if let Some(high) = high {
            emitter.emit_load_temporary_stack_slot(high, offset + 8);
        }
    }
}

/// Selects the original and replacement cell registers and their equality branch.
fn writeback_registers(arch: Arch) -> (&'static str, &'static str, &'static str, &'static str) {
    match arch {
        Arch::AArch64 => ("x9", "x10", "cmp x9, x10", "b.eq"),
        Arch::X86_64 => ("r10", "r11", "cmp r10, r11", "je"),
    }
}

/// Moves the new payload and retires the previous owner of a known destination.
pub fn emit_replace(
    emitter: &mut impl Emitter,
    label_prefix: &str,
    index: usize,
    target: &str,
    replacement: &str,
) {
    let suffix = match emitter.arch() {
        Arch::AArch64 => "",
        Arch::X86_64 => "_x",
    };
    let release_string = format!("{label_prefix}_ref_{index}_release_string{suffix}");
    let copy_new = format!("{label_prefix}_ref_{index}_copy_new{suffix}");
    let done = format!("{label_prefix}_ref_{index}_assign_done{suffix}");

    emitter.emit_push_reg_pair(target, replacement);
    emit_replace_staged(emitter, &release_string, &copy_new, None);
    emitter.label(&done);
    emitter.emit_release_temporary_stack(16);
}

/// Moves the new payload when the previous child has already been retired.
pub fn emit_replace_retired(emitter: &mut impl Emitter, target: &str, replacement: &str) {
    emitter.emit_push_reg_pair(target, replacement);
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64_move_replacement(emitter),
        Arch::X86_64 => emit_x86_64_move_replacement(emitter),
    }
    emitter.emit_release_temporary_stack(16);
}

/// Consumes the staged replacement even when the destination pointer is null.
/// The caller owns the stack record. Destination and replacement occupy its first two words.
pub fn emit_replace_staged_if_present(
    emitter: &mut impl Emitter,
    release_string: &str,
    copy_new: &str,
    drop_new: &str,
    done: &str,
) {
    emit_replace_staged(emitter, release_string, copy_new, Some(drop_new));
    emitter.emit_jump(done);
    emitter.label(drop_new);
    let result = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(result, 8);
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.label(done);
}

/// Dispatches a staged replacement through the target's Mixed storage convention.
fn emit_replace_staged(
    emitter: &mut impl Emitter,
    release_string: &str,
    copy_new: &str,
    drop_new: Option<&str>,
) {
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64_replace_staged(emitter, release_string, copy_new, drop_new),
        Arch::X86_64 => emit_x86_64_replace_staged(emitter, release_string, copy_new, drop_new),
    }
}

/// Copies one replacement ARM64 Mixed cell payload into an existing target cell.
fn emit_aarch64_replace_staged(
    emitter: &mut impl Emitter,
    release_string: &str,
    copy_new: &str,
    drop_new: Option<&str>,
) {
    emitter.instruction("ldr x9, [sp]");                                        // reload the original Mixed cell pointer for old-payload inspection
    if let Some(drop_new) = drop_new {
        emitter.instruction(&format!("cbz x9, {drop_new}"));                    // discard the replacement if the destination is absent
    }
    emitter.instruction("ldr x11, [x9]");                                       // inspect the old payload tag before overwriting the cell
    crate::emit_compare_value_tag(emitter, "x11", crate::ValueTag::STRING);   // strings own a persisted heap payload that needs safe free
    emitter.instruction(&format!("b.eq {}", release_string));                   // release string payloads through the string-safe free path
    crate::emit_compare_value_tag(emitter, "x11", crate::REFCOUNTED_VALUE_TAGS.first()); // tags below the refcounted range are scalar payloads
    emitter.instruction(&format!("b.lo {}", copy_new));                         // scalar payloads can be overwritten directly
    crate::emit_compare_value_tag(emitter, "x11", crate::REFCOUNTED_VALUE_TAGS.last()); // tags above the refcounted payload range are not released here
    emitter.instruction(&format!("b.hi {}", copy_new));                         // unknown/null payload tags can be overwritten directly
    emitter.instruction("ldr x0, [x9, #8]");                                    // pass the old refcounted child payload to the generic release helper
    emitter.emit_call_label("__rt_decref_any");
    emitter.instruction(&format!("b {}", copy_new));                            // continue with replacement after releasing the old child
    emitter.label(release_string);
    emitter.instruction("ldr x9, [sp]");                                        // reload the original Mixed cell before reading its string payload
    emitter.instruction("ldr x0, [x9, #8]");                                    // pass the old string payload pointer to the safe free helper
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.label(copy_new);
    emit_aarch64_move_replacement(emitter);
}

/// Copies one replacement x86_64 Mixed cell payload into an existing target cell.
fn emit_x86_64_replace_staged(
    emitter: &mut impl Emitter,
    release_string: &str,
    copy_new: &str,
    drop_new: Option<&str>,
) {
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // reload the original Mixed cell pointer for old-payload inspection
    if let Some(drop_new) = drop_new {
        emitter.instruction("test r10, r10");                                   // inspect the optional destination pointer
        emitter.instruction(&format!("jz {drop_new}"));                         // discard the replacement if the destination is absent
    }
    emitter.instruction("mov r9, QWORD PTR [r10]");                             // inspect the old payload tag before overwriting the cell
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::STRING);    // strings own a persisted heap payload that needs safe free
    emitter.instruction(&format!("je {}", release_string));                     // release string payloads through the string-safe free path
    crate::emit_compare_value_tag(emitter, "r9", crate::REFCOUNTED_VALUE_TAGS.first()); // tags below the refcounted range are scalar payloads
    emitter.instruction(&format!("jl {}", copy_new));                           // scalar payloads can be overwritten directly
    crate::emit_compare_value_tag(emitter, "r9", crate::REFCOUNTED_VALUE_TAGS.last()); // tags above the refcounted payload range are not released here
    emitter.instruction(&format!("jg {}", copy_new));                           // unknown/null payload tags can be overwritten directly
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // pass the old refcounted child payload to the generic release helper
    emitter.emit_call_label("__rt_decref_any");
    emitter.instruction(&format!("jmp {}", copy_new));                          // continue with replacement after releasing the old child
    emitter.label(release_string);
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // reload the original Mixed cell before reading its string payload
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // pass the old string payload pointer to the safe free helper
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.label(copy_new);
    emit_x86_64_move_replacement(emitter);
}

/// Transfers the staged payload and frees only the replacement box on aarch64.
fn emit_aarch64_move_replacement(emitter: &mut impl Emitter) {
    emitter.instruction("ldr x9, [sp]");                                        // reload the original Mixed cell pointer for direct replacement
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the replacement Mixed cell pointer
    emitter.instruction("ldr x11, [x10]");                                      // copy the replacement runtime tag
    emitter.instruction("str x11, [x9]");                                       // overwrite the target cell tag
    emitter.instruction("ldr x11, [x10, #8]");                                  // copy the replacement low payload word
    emitter.instruction("str x11, [x9, #8]");                                   // overwrite the target cell low payload word
    emitter.instruction("ldr x11, [x10, #16]");                                 // copy the replacement high payload word
    emitter.instruction("str x11, [x9, #16]");                                  // overwrite the target cell high payload word
    emitter.instruction("mov x0, x10");                                         // pass the now-empty replacement cell storage to heap_free
    emitter.emit_call_label("__rt_heap_free");
}

/// Transfers the staged payload and frees only the replacement box on x86_64.
fn emit_x86_64_move_replacement(emitter: &mut impl Emitter) {
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // reload the original Mixed cell pointer for direct replacement
    emitter.instruction("mov r11, QWORD PTR [rsp + 8]");                        // reload the replacement Mixed cell pointer
    emitter.instruction("mov r9, QWORD PTR [r11]");                             // copy the replacement runtime tag
    emitter.instruction("mov QWORD PTR [r10], r9");                             // overwrite the target cell tag
    emitter.instruction("mov r9, QWORD PTR [r11 + 8]");                         // copy the replacement low payload word
    emitter.instruction("mov QWORD PTR [r10 + 8], r9");                         // overwrite the target cell low payload word
    emitter.instruction("mov r9, QWORD PTR [r11 + 16]");                        // copy the replacement high payload word
    emitter.instruction("mov QWORD PTR [r10 + 16], r9");                        // overwrite the target cell high payload word
    emitter.instruction("mov rax, r11");                                        // pass the now-empty replacement cell storage to heap_free
    emitter.emit_call_label("__rt_heap_free");
}

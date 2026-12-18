//! Purpose:
//! Owns canonical managed-heap kinds and memory-boundary layouts.
//!
//! Called from:
//! - The elephc compiler memory subsystem.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

/// Shared string heap kind contract.
pub const STRING_HEAP_KIND: u32 = 1;
/// Shared array heap kind contract.
pub const ARRAY_HEAP_KIND: u32 = 2;
/// Shared hash heap kind contract.
pub const HASH_HEAP_KIND: u32 = 3;
/// Shared object heap kind contract.
pub const OBJECT_HEAP_KIND: u32 = 4;
/// Shared mixed heap kind contract.
pub const MIXED_HEAP_KIND: u32 = 5;
/// Shared throwable heap kind contract.
pub const THROWABLE_HEAP_KIND: u32 = 6;
/// Shared concat temp heap kind contract.
pub const CONCAT_TEMP_HEAP_KIND: u32 = 7;
/// Shared reference cell heap kind contract.
pub const REFERENCE_CELL_HEAP_KIND: u32 = 8;
/// Shared callable heap kind contract.
pub const CALLABLE_HEAP_KIND: u32 = 9;
/// Shared mbstring identity tracked contract.
pub const MBSTRING_IDENTITY_TRACKED: u32 = 1 << 24;
/// Shared x86 64 heap magic hi32 contract.
pub const X86_64_HEAP_MAGIC_HI32: u64 = 0x454C5048;

/// Stamps the canonical x86_64 heap magic above the low runtime kind bits.
pub fn x86_64_heap_kind_word(low_bits: u32) -> u64 {
    (X86_64_HEAP_MAGIC_HI32 << 32) | u64::from(low_bits)
}

/// Shared try handler slot size contract.
pub const TRY_HANDLER_SLOT_SIZE: usize = 224;

/// Shared try handler diag depth offset contract.
pub(crate) const TRY_HANDLER_DIAG_DEPTH_OFFSET: usize = 16;

/// Shared try handler jmp buf offset contract.
pub(crate) const TRY_HANDLER_JMP_BUF_OFFSET: usize = 24;

/// Shared boundary active contract.
pub const BOUNDARY_ACTIVE: &str = "_elephc_boundary_active";

/// Shared boundary status contract.
pub const BOUNDARY_STATUS: &str = "_elephc_boundary_status";

/// Shared status allocation failure contract.
pub const STATUS_ALLOCATION_FAILURE: i32 = 3;

/// Legacy scalar null marker accepted at memory-container boundaries.
pub const NULL_SENTINEL: i64 = 0x7fff_ffff_ffff_fffe;

/// Emits null-container branching using the shared scalar representation contract.
pub fn emit_branch_if_null_container(
    emitter: &mut impl crate::Emitter,
    value_reg: &str,
    scratch_reg: &str,
    label: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("cbz {}, {}", value_reg, label));      // zero container pointers take the caller's null path
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("b.eq {}", label));                    // sentinel-null containers take the caller's null path
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("test {}, {}", value_reg, value_reg)); // is the container pointer zero (PHP null)?
            emitter.instruction(&format!("jz {}", label));                      // zero container pointers take the caller's null path
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("je {}", label));                      // sentinel-null containers take the caller's null path
        }
    }
}

/// Bytes in a Mixed cell: one tag word and two payload words.
pub const MIXED_CELL_SIZE: usize = 24;
/// Offset of the first payload word in a Mixed cell.
pub(crate) const MIXED_LOW_OFFSET: usize = 8;
/// Bytes in the payload of a managed native reference cell.
pub const REFERENCE_CELL_SIZE: usize = 16;
/// Typed persistent-string storage kind.
pub const STRING_KIND: crate::HeapKind = crate::HeapKind::new(STRING_HEAP_KIND);
/// Typed indexed-array storage kind.
pub const ARRAY_KIND: crate::HeapKind = crate::HeapKind::new(ARRAY_HEAP_KIND);
/// Typed associative-hash storage kind.
pub const HASH_KIND: crate::HeapKind = crate::HeapKind::new(HASH_HEAP_KIND);
/// Typed object storage kind.
pub const OBJECT_KIND: crate::HeapKind = crate::HeapKind::new(OBJECT_HEAP_KIND);
/// Typed boxed-cell storage kind.
pub const MIXED_KIND: crate::HeapKind = crate::HeapKind::new(MIXED_HEAP_KIND);
/// Typed Throwable storage kind.
pub const THROWABLE_KIND: crate::HeapKind = crate::HeapKind::new(THROWABLE_HEAP_KIND);
/// Typed transient concatenation storage kind.
pub const CONCAT_TEMP_KIND: crate::HeapKind = crate::HeapKind::new(CONCAT_TEMP_HEAP_KIND);
/// Typed managed reference-cell storage kind.
pub const REFERENCE_CELL_KIND: crate::HeapKind = crate::HeapKind::new(REFERENCE_CELL_HEAP_KIND);
/// Typed callable-descriptor storage kind.
pub const CALLABLE_KIND: crate::HeapKind = crate::HeapKind::new(CALLABLE_HEAP_KIND);

/// Complete uniform managed-heap kind namespace.
pub const MANAGED_HEAP_KINDS: [crate::HeapKind; 9] = [
    STRING_KIND,
    ARRAY_KIND,
    HASH_KIND,
    OBJECT_KIND,
    MIXED_KIND,
    THROWABLE_KIND,
    CONCAT_TEMP_KIND,
    REFERENCE_CELL_KIND,
    CALLABLE_KIND,
];

/// Rejects duplicate or zero heap-kind registrations at compile time.
const _: () = {
    let mut left = 0;
    while left < MANAGED_HEAP_KINDS.len() {
        assert!(MANAGED_HEAP_KINDS[left].raw() > 0);
        let mut right = left + 1;
        while right < MANAGED_HEAP_KINDS.len() {
            assert!(MANAGED_HEAP_KINDS[left].raw() != MANAGED_HEAP_KINDS[right].raw());
            right += 1;
        }
        left += 1;
    }
};

/// Returns the byte offset of a declared slot following the class id.
/// At the declared slot count this is also the end of the fixed object payload.
pub const fn object_declared_slot_offset(index: usize) -> usize {
    8 + index * 16
}

/// Bytes of the headerless Mixed cell that native code can borrow on its stack.
pub const BORROWED_MIXED_CELL_BYTES: usize = 24;

/// Writes a tag and both borrowed payload words into a caller-owned stack cell.
pub fn emit_store_borrowed_mixed_pair(
    emitter: &mut impl crate::TargetAbi, cell: &str, tag: crate::ValueTag, low: &str, high: &str,
) {
    emitter.emit_store_to_address(low, cell, MIXED_LOW_OFFSET);
    emitter.emit_store_to_address(high, cell, 16);
    let result = emitter.int_result_reg();
    crate::emit_load_value_tag(emitter, result, tag);
    emitter.emit_store_to_address(result, cell, 0);
}

/// Writes one borrowed payload word and its statically selected tag into a stack cell.
pub fn emit_store_borrowed_mixed_word(
    emitter: &mut impl crate::TargetAbi, cell: &str, tag: crate::ValueTag, word: &str,
) {
    emitter.emit_store_to_address(word, cell, MIXED_LOW_OFFSET);
    let result = emitter.int_result_reg();
    crate::emit_load_value_tag(emitter, result, tag);
    emitter.emit_store_to_address(result, cell, 0);
    emitter.emit_store_zero_to_address(cell, 16);
}

/// Writes one borrowed payload word and its runtime tag into a stack cell.
pub fn emit_store_borrowed_mixed_tagged_word(
    emitter: &mut impl crate::TargetAbi, cell: &str, tag: &str, word: &str,
) {
    emitter.emit_store_to_address(word, cell, MIXED_LOW_OFFSET);
    emitter.emit_store_to_address(tag, cell, 0);
    emitter.emit_store_zero_to_address(cell, 16);
}

/// Loads the tag from an already selected raw Mixed cell.
pub fn emit_load_mixed_tag(emitter: &mut impl crate::TargetAbi, dest: &str, cell: &str) {
    emitter.emit_load_from_address(dest, cell, 0);
}

/// Loads the first payload word from an already selected raw Mixed cell.
pub fn emit_load_mixed_low(emitter: &mut impl crate::TargetAbi, dest: &str, cell: &str) {
    emitter.emit_load_from_address(dest, cell, MIXED_LOW_OFFSET);
}

/// Loads the second payload word from an already selected raw Mixed cell.
pub fn emit_load_mixed_high(emitter: &mut impl crate::TargetAbi, dest: &str, cell: &str) {
    emitter.emit_load_from_address(dest, cell, 16);
}

/// Loads both payload words from an already selected raw Mixed cell.
pub fn emit_load_mixed_pair(
    emitter: &mut impl crate::TargetAbi,
    low: &str,
    high: &str,
    cell: &str,
) {
    if low == cell {
        emit_load_mixed_high(emitter, high, cell);
        emit_load_mixed_low(emitter, low, cell);
    } else {
        emit_load_mixed_low(emitter, low, cell);
        emit_load_mixed_high(emitter, high, cell);
    }
}

/// Loads the first Mixed payload word directly into a target floating-point register.
pub fn emit_load_mixed_float_payload(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    cell: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("ldr {destination}, [{cell}, #8]"));   // load the Mixed float payload through its canonical offset
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("movq {destination}, QWORD PTR [{cell} + 8]")); // load the Mixed float payload through its canonical offset
        }
    }
}

/// Projects the address of the first payload word inside a raw Mixed cell.
pub fn emit_mixed_low_address(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    cell: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("add {destination}, {cell}, #8"));     // project the first Mixed payload word
        }
        crate::Arch::X86_64 if destination == cell => {
            emitter.instruction(&format!("add {destination}, 8"));              // project the aliased first Mixed payload word
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("lea {destination}, [{cell} + 8]"));   // project the first Mixed payload word
        }
    }
}

/// Stores the tag into an already selected raw Mixed cell.
pub fn emit_store_mixed_tag(emitter: &mut impl crate::TargetAbi, value: &str, cell: &str) {
    emitter.emit_store_to_address(value, cell, 0);
}

/// Stores the first payload word into an already selected raw Mixed cell.
pub fn emit_store_mixed_low(emitter: &mut impl crate::TargetAbi, value: &str, cell: &str) {
    emitter.emit_store_to_address(value, cell, 8);
}

/// Stores the second payload word into an already selected raw Mixed cell.
pub fn emit_store_mixed_high(emitter: &mut impl crate::TargetAbi, value: &str, cell: &str) {
    emitter.emit_store_to_address(value, cell, 16);
}

/// Stores both payload words into an already selected raw Mixed cell.
pub fn emit_store_mixed_pair(
    emitter: &mut impl crate::TargetAbi,
    low: &str,
    high: &str,
    cell: &str,
) {
    emit_store_mixed_low(emitter, low, cell);
    emit_store_mixed_high(emitter, high, cell);
}

/// Stores a complete borrowed Mixed triple without exposing its word offsets.
pub fn emit_store_mixed_triple(
    emitter: &mut impl crate::TargetAbi,
    tag: &str,
    low: &str,
    high: &str,
    cell: &str,
) {
    emit_store_mixed_tag(emitter, tag, cell);
    emit_store_mixed_pair(emitter, low, high, cell);
}

/// Addresses one Mixed cell in a temporary stack array owned by the caller.
pub fn emit_temporary_mixed_cell_address(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    index: usize,
) {
    emitter.emit_temporary_stack_address(destination, index * MIXED_CELL_SIZE);
}

/// Addresses one Mixed-shaped descriptor in an indexed contiguous table.
///
/// `scratch` must be distinct from `base`, `index`, and `destination`.
pub fn emit_indexed_mixed_cell_address(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    base: &str,
    index: &str,
    scratch: &str,
) {
    debug_assert_ne!(scratch, base);
    debug_assert_ne!(scratch, index);
    debug_assert_ne!(scratch, destination);
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("add {scratch}, {index}, {index}, lsl #1")); // scale the descriptor index to three native words
            emitter.instruction(&format!("add {destination}, {base}, {scratch}, lsl #3")); // select the indexed Mixed-shaped descriptor
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("lea {scratch}, [{index} + {index} * 2]")); // scale the descriptor index to three native words
            emitter.instruction(&format!("lea {destination}, [{base} + {scratch} * 8]")); // select the indexed Mixed-shaped descriptor
        }
    }
}

/// Stores an immediate tag without exposing target-specific Mixed layout instructions.
///
/// Clobbers one target ABI scratch register through [`crate::emit_store_value_tag`].
pub fn emit_store_mixed_tag_immediate(
    emitter: &mut impl crate::TargetAbi,
    tag: crate::ValueTag,
    cell: &str,
) {
    crate::emit_store_value_tag(emitter, cell, 0, tag);
}

/// Clears the unused high word of a pointer-backed Mixed value.
pub fn emit_clear_mixed_high(emitter: &mut impl crate::TargetAbi, cell: &str) {
    emitter.emit_store_zero_to_address(cell, 16);
}

/// Clears the first payload word of a Mixed value without exposing its offset.
pub fn emit_clear_mixed_low(emitter: &mut impl crate::TargetAbi, cell: &str) {
    emitter.emit_store_zero_to_address(cell, 8);
}

/// Clears both payload words of a scalar or null Mixed value.
pub fn emit_clear_mixed_payload(emitter: &mut impl crate::TargetAbi, cell: &str) {
    emit_clear_mixed_low(emitter, cell);
    emit_clear_mixed_high(emitter, cell);
}

/// Publishes a complete pointer-backed Mixed value with its unused high word cleared.
pub fn emit_publish_mixed_pointer(
    emitter: &mut impl crate::TargetAbi,
    cell: &str,
    tag: crate::ValueTag,
    payload: &str,
) {
    let scratch = [
        emitter.secondary_scratch_reg(),
        emitter.symbol_scratch_reg(),
        emitter.tertiary_scratch_reg(),
    ]
    .into_iter()
    .find(|register| *register != cell && *register != payload)
    .expect("the target ABI must expose a publication scratch register");
    emitter.emit_load_int_immediate(scratch, i64::from(tag.raw()));
    emit_store_mixed_tag(emitter, scratch, cell);
    emit_store_mixed_low(emitter, payload, cell);
    emit_clear_mixed_high(emitter, cell);
}

#[cfg(test)]
mod tests {
    use super::NULL_SENTINEL;

    /// Locks the canonical null sentinel bit pattern shared by every producer and consumer.
    #[test]
    fn null_sentinel_constant_value() {
        assert_eq!(NULL_SENTINEL, 0x7fff_ffff_ffff_fffe_u64 as i64);
        assert_eq!(NULL_SENTINEL, i64::MAX - 1);
    }

    /// Keeps the floating-point view distinct from PHP's canonical NaN value.
    #[test]
    fn null_sentinel_reads_as_a_distinct_quiet_nan() {
        let sentinel = f64::from_bits(NULL_SENTINEL as u64);
        assert!(sentinel.is_nan(), "float miss marker must be a NaN");
        assert_ne!(NULL_SENTINEL as u64 & (1 << 51), 0, "must be a quiet NaN");
        assert_ne!(
            NULL_SENTINEL as u64,
            f64::NAN.to_bits(),
            "must not collide with the canonical NAN a PHP program can store"
        );
    }
}

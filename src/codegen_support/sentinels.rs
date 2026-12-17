//! Purpose:
//! Canonical home for the in-band runtime sentinel constants and the tagged-scalar
//! (`PhpType::TaggedScalar`) value helpers shared across codegen.
//!
//! Called from:
//! - `crate::codegen` emitters that produce or detect sentinel-encoded or tagged null values.
//! - x86_64 heap emitters/checkers that stamp or validate the uniform heap-header kind word.
//!
//! Key details:
//! - The null sentinel is an in-band i64 (`PHP_INT_MAX - 1`): every i64 bit pattern is a valid
//!   PHP int, so the real integer `9223372036854775806` collides with it. The structural fix
//!   (`NullRepr::Tagged`) replaces sentinel checks with the tagged scalar representation.
//! - The uninitialized-property sentinel lives in a separate metadata word (`offset + 8`),
//!   never in the value word, so it does not collide with property values.
//! - A tagged scalar is two words: payload in the integer result register (`x0`/`rax`), tag in
//!   the adjacent register (`x1`/`rdx`); on the stack the payload sits at `offset` and the tag
//!   at `offset - 8`, mirroring the `Str` pointer/length layout. Tag values reuse the runtime
//!   value tag scheme so a tagged scalar is word-compatible with a Mixed cell's tag/payload.
//! - x86_64 heap headers carry `X86_64_HEAP_MAGIC_HI32` ("ELPH") in the high 32 bits. Every
//!   stamp must go through `x86_64_heap_kind_word`; every magic check must compare against
//!   `X86_64_HEAP_MAGIC_HI32`. Local copies of either constant are forbidden.
//! - Uniform heap kinds are a single numeric namespace on both architectures. New managed
//!   shapes must be registered here so the compile-time uniqueness gate catches collisions.
//! - The compact Throwable payload's creation-line slot lives here for the same reason as the
//!   heap-header word: it is written by a dozen emitters across `codegen` and read by the runtime
//!   emitters in `codegen_support::runtime`, which cannot see `codegen`. Every allocator of that
//!   payload must write the slot, since `__rt_heap_alloc` recycles blocks without zeroing them.

use std::cell::Cell;

use super::emit::Emitter;
use super::platform::Arch;

/// Selects how codegen represents PHP `null` in scalar slots.
///
/// `Tagged` (default) gives null-capable scalar slots the inline two-word
/// `PhpType::TaggedScalar` representation, making the full i64 range representable.
/// `Sentinel` is the legacy opt-out: it stores the in-band `NULL_SENTINEL` i64, which
/// collides with the real integer `9223372036854775806`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NullRepr {
    /// In-band `PHP_INT_MAX - 1` sentinel in one-word scalar slots (legacy opt-out).
    Sentinel,
    /// Inline two-word `{payload, tag}` scalars for null-capable slots (default).
    #[default]
    Tagged,
}

thread_local! {
    /// Active null representation for the compilation running on this thread. One compilation
    /// is single-threaded, so a thread-local avoids threading the flag through every emitter
    /// signature; `generate`/`generate_user_asm` set it unconditionally at entry.
    static NULL_REPR: Cell<NullRepr> = const { Cell::new(NullRepr::Tagged) };
}

/// Installs the null representation for the compilation running on this thread. Must run
/// before type checking: parameter specialization consults it for null-capable widening.
pub fn set_null_repr(repr: NullRepr) {
    NULL_REPR.with(|cell| cell.set(repr));
}

/// Returns the null representation installed for the compilation on this thread.
pub(crate) fn null_repr() -> NullRepr {
    NULL_REPR.with(|cell| cell.get())
}

/// Returns true when the active compilation uses the tagged null representation.
pub(crate) fn null_repr_is_tagged() -> bool {
    NULL_REPR.with(|cell| cell.get()) == NullRepr::Tagged
}

/// In-band null marker for unboxed scalar slots: `0x7fff_ffff_ffff_fffe` (= `PHP_INT_MAX - 1`).
pub(crate) const NULL_SENTINEL: i64 = 0x7fff_ffff_ffff_fffe;

/// Marker stored in a typed property's metadata word while the property is uninitialized:
/// `0x7fff_ffff_ffff_fffd` (= `PHP_INT_MAX - 2`).
pub(crate) const UNINITIALIZED_TYPED_PROPERTY_SENTINEL: i64 = 0x7fff_ffff_ffff_fffd;

/// The payload word an explicit `unset()` leaves in a typed property slot beside the uninitialized
/// marker. A never-initialized slot keeps payload zero, so the two states differ in this word
/// alone: every consumer that reads only the marker is unaffected, and a small non-heap value is
/// skipped by every release helper.
pub(crate) const UNSET_TYPED_PROPERTY_PAYLOAD: i64 = 1;

/// Runtime value tag carried by a tagged scalar holding a PHP int (matches
/// `runtime_value_tag(PhpType::Int)`).
pub(crate) const TAGGED_SCALAR_TAG_INT: i64 = 0;

/// Runtime value tag carried by a tagged scalar holding PHP null (matches
/// `runtime_value_tag(PhpType::Void)`).
pub(crate) const TAGGED_SCALAR_TAG_NULL: i64 = 8;

/// Indexed-array header value_type for inline `{payload, tag}` tagged-scalar slots.
/// This is an internal array-storage tag, not a boxed Mixed runtime value tag.
pub(crate) const TAGGED_SCALAR_ARRAY_VALUE_TYPE: i64 = 11;

/// Runtime value tag of a raw `?ptr<T>` word stored in an array or hash.
///
/// Pointer arrays carry it in their header value_type and pointer hash entries in their entry
/// tag, so readers that see only the container (`json_encode`, `var_dump`, mixed reads) show a 0
/// word as PHP null and any other word as its integer address. Boxing normalizes it, so a mixed
/// cell never carries it; typed pointer reads ignore it and load the raw word.
///
/// This is 14, not 13: tag 13 is `ARRAY_LOCAL_REF_CELL_TAG`, the box tag of an array element that
/// is a PHP reference. `__rt_mixed_from_value` normalizes THIS tag to null/int while boxing, so
/// sharing the number made every local reference marker box as an integer (the address of its
/// cell) and every read of `[&$x]` print a pointer. Keep the two apart.
pub(crate) const POINTER_ARRAY_VALUE_TYPE: i64 = 14;

/// Rewrites a `POINTER_ARRAY_VALUE_TYPE` tag in `tag_reg` to the PHP value its word stands for.
///
/// A 0 word in `lo_reg` becomes tag 8 (PHP null) and any other word tag 0 (an integer address);
/// every other tag is left alone. Value walkers (`var_dump`, `print_r`, `serialize`) call it on
/// entry so a raw `?ptr<T>` element from a pointer container renders like the value it boxes to.
/// `scratch_reg` is clobbered, and `done_label` must be unique in the emitted runtime.
pub(crate) fn emit_normalize_pointer_word_tag(
    emitter: &mut Emitter,
    tag_reg: &str,
    lo_reg: &str,
    scratch_reg: &str,
    done_label: &str,
) {
    // -- a raw ?ptr<T> word renders as PHP null for 0 and as an integer address otherwise --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", tag_reg, POINTER_ARRAY_VALUE_TYPE)); // is this a raw ?ptr<T> word?
            emitter.instruction(&format!("b.ne {}", done_label));               // every other tag keeps its meaning
            emitter.instruction(&format!("mov {}, #8", scratch_reg));           // runtime tag 8 = PHP null for the null pointer word
            emitter.instruction(&format!("cmp {}, #0", lo_reg));                // is this the null pointer word?
            emitter.instruction(&format!("csel {}, {}, xzr, eq", tag_reg, scratch_reg)); // 0 renders as null, any address as an integer
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", tag_reg, POINTER_ARRAY_VALUE_TYPE)); // is this a raw ?ptr<T> word?
            emitter.instruction(&format!("jne {}", done_label));                // every other tag keeps its meaning
            emitter.instruction(&format!("mov {}, 0", tag_reg));                // runtime tag 0 = integer for a live pointer address
            emitter.instruction(&format!("mov {}, 8", scratch_reg));            // runtime tag 8 = PHP null for the null pointer word
            emitter.instruction(&format!("test {}, {}", lo_reg, lo_reg));       // is this the null pointer word?
            emitter.instruction(&format!("cmovz {}, {}", tag_reg, scratch_reg)); // 0 renders as null
        }
    }
    emitter.label(done_label);
}

/// Value tag a class property descriptor (`_class_vd_desc_*`, `_class_prop_desc_*`,
/// `_class_json_desc_*`, `_class_serprop_*`) carries for an inline `{payload, tag}` slot.
///
/// A `?int` property stores its runtime tag in the slot's HIGH word, so no single static tag
/// describes it: `0` would render a null as the sentinel integer, and `7` (the tag every other
/// union gets) makes the walker dereference the integer payload as a Mixed cell pointer — the
/// segfault `var_dump($objectWithNullableInt)` hit (#1503). Walkers replace this marker with
/// the slot's high word before dispatching, via [`emit_resolve_tagged_scalar_property_tag`].
/// It is deliberately outside the runtime value tag range (0-10), and the GC descriptor never
/// carries it: there a tagged slot is `0`, since it owns no heap reference.
pub(crate) const TAGGED_SCALAR_PROPERTY_TAG: u64 = 12;

/// Value tag a class property descriptor carries for a null-only slot: an untyped property
/// whose inferred storage type is still `Void` because no write in the program gives it a
/// non-null value.
///
/// Such a slot holds the in-band [`NULL_SENTINEL`] in its low word and owns nothing. The
/// descriptors used to describe it as an `int` (`_class_json_desc_*`, so `json_encode` printed
/// the sentinel as `9223372036854775806`) or as a boxed Mixed cell (`_class_vd_desc_*` and
/// friends, so `var_dump` dereferenced the sentinel and crashed). It is runtime tag 8, PHP null:
/// every walker already renders that tag as `NULL` without reading the payload, and the
/// unserialize hydrator ignores a value aimed at such a row because the slot has no storage
/// for it. Reference slots keep their payload tag: their cell is not the null-only word.
pub(crate) const NULL_ONLY_PROPERTY_TAG: u64 = 8;

/// Accepted-tag mask bit that admits a `false` member's boxed tag-3 payload only when it is zero.
///
/// `true` and `false` share runtime value tag 3, so a declared `false` (or `int|false`) member
/// cannot be expressed by a tag bit alone. `serprop_accepted_mask` sets this bit instead of tag
/// bit 3 for a `False` member, and the unserialize hydration check additionally requires a zero
/// payload when it is set. It sits above the runtime value tag range (0-10) so it never collides
/// with a tag bit.
pub(crate) const SERPROP_FALSE_ONLY_BIT: u64 = 1 << 11;

/// Replaces a reference-bound slot's words with the value its cell holds.
///
/// `tag_reg` holds the descriptor tag, `lo_reg`/`hi_reg` the slot's two words as loaded, and
/// `tmp_reg` is any free register. A descriptor tag without [`SERPROP_REFERENCE_PROPERTY_FLAG`]
/// passes through untouched, so a walker runs this right after loading a row and keeps its
/// existing `(tag, low word, high word)` dispatch. Run it BEFORE
/// [`emit_resolve_tagged_scalar_property_tag`]: a `?int` reference cell carries its runtime tag
/// in the cell's high word.
pub(crate) fn emit_deref_reference_property_slot(
    emitter: &mut Emitter,
    tag_reg: &str,
    lo_reg: &str,
    hi_reg: &str,
    tmp_reg: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbz {}, #8, 1f", tag_reg));           // a plain slot keeps its own words
            emitter.instruction(&format!("and {}, {}, #0xff", tag_reg, tag_reg)); // fold the reference flag out of the descriptor tag
            emitter.instruction(&format!("mov {}, {}", tmp_reg, lo_reg));       // the slot's low word is the reference-cell pointer
            emitter.instruction(&format!("ldr {}, [{}]", lo_reg, tmp_reg));     // load the cell's payload word
            emitter.instruction(&format!("ldr {}, [{}, #8]", hi_reg, tmp_reg)); // load the cell's high word
            emitter.label("1");
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {}, 0x100", tag_reg));           // is this a reference-bound slot?
            emitter.instruction("jz 1f");                                       // a plain slot keeps its own words
            emitter.instruction(&format!("and {}, 0xff", tag_reg));             // fold the reference flag out of the descriptor tag
            emitter.instruction(&format!("mov {}, {}", tmp_reg, lo_reg));       // the slot's low word is the reference-cell pointer
            emitter.instruction(&format!("mov {}, QWORD PTR [{}]", lo_reg, tmp_reg)); // load the cell's payload word
            emitter.instruction(&format!("mov {}, QWORD PTR [{} + 8]", hi_reg, tmp_reg)); // load the cell's high word
            emitter.label("1");
        }
    }
}

/// Uniform low-byte heap kinds shared by allocation producers, ownership dispatchers and GC.
///
/// These values describe top-level managed allocations. They are unrelated to Mixed runtime
/// tags, indexed-array value types and resource subtypes, which use separate namespaces.
pub(crate) const STRING_HEAP_KIND: u32 = 1;
pub(crate) const ARRAY_HEAP_KIND: u32 = 2;
pub(crate) const HASH_HEAP_KIND: u32 = 3;
pub(crate) const OBJECT_HEAP_KIND: u32 = 4;
pub(crate) const MIXED_HEAP_KIND: u32 = 5;
pub(crate) const THROWABLE_HEAP_KIND: u32 = 6;
/// Heap-backed `.` result that remains transient until `__rt_str_persist` adopts it.
pub(crate) const CONCAT_TEMP_HEAP_KIND: u32 = 7;
/// Independently owned reference cell whose payload descriptor occupies bits 8 through 14.
pub(crate) const REFERENCE_CELL_HEAP_KIND: u32 = 8;

/// Property descriptor rows preserve the payload tag and mark a native reference-cell slot.
pub(crate) const SERPROP_REFERENCE_PROPERTY_FLAG: u64 = 1 << 8;
/// Serialization rows mark unconstrained Mixed cells that can share a canonical PHP wrapper.
pub(crate) const SERPROP_MIXED_REFERENCE_PROPERTY_FLAG: u64 = 1 << 9;
/// Property metadata authenticates an owned scalar cell that may adopt a canonical PHP wrapper.
pub(crate) const CANONICAL_SCALAR_PROPERTY_FLAG: u64 = 1 << 10;

/// JSON property descriptors preserve the payload tag and mark an indirect reference cell.
pub(crate) const JSON_REFERENCE_PROPERTY_FLAG: u64 = 1 << 8;
/// JSON omits declared properties whose native initialization marker is still unset.
pub(crate) const JSON_DECLARED_PROPERTY_FLAG: u64 = 1 << 9;

/// Heap-header flag marking a string whose native identity is registered with mbstring.
///
/// Heap identity registration hooks (bind, copy, fresh, and persist) set this bit.
/// Collector passes preserve it on non-graph string headers, and `__rt_heap_free()` uses it
/// to skip the full bridge callback for strings without native identity metadata.
pub(crate) const MBSTRING_IDENTITY_TRACKED: u32 = 1 << 24;

/// Heap-owned callable descriptor with typed capture metadata.
pub(crate) const CALLABLE_HEAP_KIND: u32 = 9;

/// Payload bytes of a managed reference cell: `value@0`, `inner_tag@8`, canary`@16`.
pub(crate) const REFERENCE_CELL_PAYLOAD_BYTES: i64 = 24;

/// Byte offset of a managed reference cell's canary word.
pub(crate) const REFERENCE_CELL_CANARY_OFFSET: i64 = 16;

/// Key of the canary word every managed reference cell carries at `+16`: the cell's own address
/// XOR this key. `__rt_reference_cell_owner` proves an address is an exact live cell by this word
/// in O(1); it used to walk the heap from its start to the address, which was a fifth of a
/// compiled Symfony request. An interior word cannot spell a function of its own address by
/// accident, and `__rt_heap_free` clears the word, so stale storage never keeps it. The top bit is
/// set so the stored word never reads as a heap or user-space pointer to the cycle collector.
pub(crate) const REFERENCE_CELL_CANARY_KEY: u64 = 0xC311_5EF0_A7D1_9B3D;

/// Stores the canary of the just-allocated managed reference cell in `cell_reg`, using `scratch`.
pub(crate) fn emit_store_reference_cell_canary(emitter: &mut Emitter, cell_reg: &str, scratch: &str) {
    crate::codegen_support::abi::emit_load_int_immediate(emitter, scratch, REFERENCE_CELL_CANARY_KEY as i64);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("eor {scratch}, {scratch}, {cell_reg}")); // derive the canary from the cell's own address
            emitter.instruction(&format!("str {scratch}, [{cell_reg}, #{REFERENCE_CELL_CANARY_OFFSET}]")); // publish the exact-cell proof the owner check reads
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("xor {scratch}, {cell_reg}"));         // derive the canary from the cell's own address
            emitter.instruction(&format!("mov QWORD PTR [{cell_reg} + {REFERENCE_CELL_CANARY_OFFSET}], {scratch}")); // publish the exact-cell proof the owner check reads
        }
    }
}

/// The complete registered top-level heap-kind namespace.
const MANAGED_HEAP_KINDS: [u32; 10] = [
    STRING_HEAP_KIND,
    ARRAY_HEAP_KIND,
    HASH_HEAP_KIND,
    OBJECT_HEAP_KIND,
    MIXED_HEAP_KIND,
    THROWABLE_HEAP_KIND,
    CONCAT_TEMP_HEAP_KIND,
    REFERENCE_CELL_HEAP_KIND,
    CALLABLE_HEAP_KIND,
    GLOBAL_REF_CELL_HEAP_KIND as u32,
];

/// Reject duplicate heap-kind registrations at compile time. The reference-cell allocator
/// previously reused concat temporary kind 7, which made generic ownership dispatch inspect a
/// transient string buffer as a reference cell.
const _: () = {
    let mut left = 0;
    while left < MANAGED_HEAP_KINDS.len() {
        assert!(MANAGED_HEAP_KINDS[left] > 0 && MANAGED_HEAP_KINDS[left] <= u8::MAX as u32);
        let mut right = left + 1;
        while right < MANAGED_HEAP_KINDS.len() {
            assert!(MANAGED_HEAP_KINDS[left] != MANAGED_HEAP_KINDS[right]);
            right += 1;
        }
        left += 1;
    }
};

/// Folds the tagged-scalar marker out of a just-loaded property descriptor row.
///
/// Same operation as [`emit_resolve_tagged_scalar_property_tag`]; `_scratch_reg` is accepted for
/// the older call shape and is not needed.
pub(crate) fn emit_resolve_prop_desc_tag(
    emitter: &mut Emitter,
    tag_reg: &str,
    hi_reg: &str,
    _scratch_reg: &str,
) {
    emit_resolve_tagged_scalar_property_tag(emitter, tag_reg, hi_reg);
}


/// Heap kind stamped on a request-lifetime global reference cell.
///
/// The uniform dispatcher intentionally treats this private kind as opaque; the owning global
/// slot and tag-12 array markers release it through `__rt_global_ref_cell_decref`. It must not
/// reuse `REFERENCE_CELL_HEAP_KIND` (8), which the dispatcher releases as a managed cell, nor
/// `CALLABLE_HEAP_KIND` (9).
pub(crate) const GLOBAL_REF_CELL_HEAP_KIND: u8 = 10;

/// Returns the register holding a tagged scalar's tag word; the payload word lives in the
/// integer result register. AArch64: `x1`. x86_64: `rdx` (mirrors the `Str` second word).
pub(crate) fn tagged_scalar_tag_reg(emitter: &Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    }
}

/// Materializes PHP null as a tagged scalar: the canonical null payload word plus the null
/// tag in the tag register. The payload uses `NULL_SENTINEL` (not zero) so boxing a tagged
/// null into a Mixed cell produces exactly the same `{tag 8, sentinel payload}` words as the
/// legacy boxed null — `__rt_mixed_strict_eq` compares payload words even for the null tag.
pub(crate) fn emit_tagged_scalar_null(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            super::abi::emit_load_int_immediate(emitter, "x0", NULL_SENTINEL);
            emitter.instruction(&format!("mov x1, #{}", TAGGED_SCALAR_TAG_NULL)); // runtime tag 8 marks the tagged scalar as PHP null
        }
        Arch::X86_64 => {
            super::abi::emit_load_int_immediate(emitter, "rax", NULL_SENTINEL);
            emitter.instruction(&format!("mov rdx, {}", TAGGED_SCALAR_TAG_NULL)); // runtime tag 8 marks the tagged scalar as PHP null
        }
    }
}

/// Tags the integer currently in the result register as a non-null tagged scalar by loading
/// the int tag into the tag register. The payload word is left untouched.
pub(crate) fn emit_tagged_scalar_from_int_result(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x1, #{}", TAGGED_SCALAR_TAG_INT)); // runtime tag 0 marks the tagged scalar payload as an int
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdx, {}", TAGGED_SCALAR_TAG_INT)); // runtime tag 0 marks the tagged scalar payload as an int
        }
    }
}

/// Branches to `label` when the container pointer in `value_reg` represents PHP null:
/// either a zero pointer or the in-band `NULL_SENTINEL` that missed reads of refcounted
/// slots materialize. Clobbers `scratch_reg` with the sentinel bit pattern. Used to keep
/// container reads from dereferencing a null/sentinel receiver (issue #526).
pub(crate) fn emit_branch_if_null_container(
    emitter: &mut Emitter,
    value_reg: &str,
    scratch_reg: &str,
    label: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz {}, {}", value_reg, label));      // zero container pointers take the caller's null path
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("b.eq {}", label));                    // sentinel-null containers take the caller's null path
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {}, {}", value_reg, value_reg)); // is the container pointer zero (PHP null)?
            emitter.instruction(&format!("jz {}", label));                      // zero container pointers take the caller's null path
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("je {}", label));                      // sentinel-null containers take the caller's null path
        }
    }
}

/// Replaces the in-band `NULL_SENTINEL` in `value_reg` with a zero pointer, leaving any
/// other value untouched. Clobbers `scratch_reg` with the sentinel bit pattern. Used where
/// a null container must be representable by the cheap zero check alone — e.g. the
/// by-reference foreach iterator source slot, whose live length is re-read every iteration
/// (issue #556). Zero-pointer inputs are already normal and pass through unchanged.
pub(crate) fn emit_normalize_null_container_to_zero(
    emitter: &mut Emitter,
    value_reg: &str,
    scratch_reg: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("csel {}, xzr, {}, eq", value_reg, value_reg)); // fold the sentinel into the canonical zero container pointer
        }
        Arch::X86_64 => {
            super::abi::emit_load_int_immediate(emitter, scratch_reg, NULL_SENTINEL);
            emitter.instruction(&format!("cmp {}, {}", value_reg, scratch_reg)); // does the container carry the in-band null sentinel?
            emitter.instruction(&format!("mov {}, 0", scratch_reg));            // materialize the zero replacement without disturbing the comparison flags
            emitter.instruction(&format!("cmove {}, {}", value_reg, scratch_reg)); // fold the sentinel into the canonical zero container pointer
        }
    }
}

/// Branches to `label` when the tagged scalar in the result registers is PHP null
/// (tag register == null tag).
pub(crate) fn emit_branch_if_tagged_scalar_null(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x1, #{}", TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            emitter.instruction(&format!("b.eq {}", label));                    // branch when the tagged scalar is PHP null
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp rdx, {}", TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            emitter.instruction(&format!("je {}", label));                      // branch when the tagged scalar is PHP null
        }
    }
}

/// Replaces a property descriptor's [`TAGGED_SCALAR_PROPERTY_TAG`] in `tag_reg` with the
/// runtime tag the slot itself carries in its high word, already loaded into `high_word_reg`.
/// Every other descriptor tag passes through unchanged, so a walker can run this right after
/// loading a row's tag and keep its existing `(tag, low word, high word)` dispatch.
pub(crate) fn emit_resolve_tagged_scalar_property_tag(
    emitter: &mut Emitter,
    tag_reg: &str,
    high_word_reg: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", tag_reg, TAGGED_SCALAR_PROPERTY_TAG)); // is this an inline tagged-scalar property slot?
            emitter.instruction(&format!("csel {}, {}, {}, eq", tag_reg, high_word_reg, tag_reg)); // such a slot carries its runtime tag in its high word
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", tag_reg, TAGGED_SCALAR_PROPERTY_TAG)); // is this an inline tagged-scalar property slot?
            emitter.instruction(&format!("cmove {}, {}", tag_reg, high_word_reg)); // such a slot carries its runtime tag in its high word
        }
    }
}

/// Narrows the tagged scalar in the result registers to a plain int, coercing null to zero
/// (PHP `(int)null === 0`). Leaves the int payload in the integer result register.
pub(crate) fn emit_tagged_scalar_to_int_null_as_zero(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x1, #{}", TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            emitter.instruction("csel x0, xzr, x0, eq");                        // replace the payload with zero when the tagged scalar is null
        }
        Arch::X86_64 => {
            emitter.instruction("xor r11, r11");                                // materialize the zero replacement for a null tagged scalar payload
            emitter.instruction(&format!("cmp rdx, {}", TAGGED_SCALAR_TAG_NULL)); // does the tagged scalar carry the runtime null tag?
            emitter.instruction("cmove rax, r11");                              // replace the payload with zero when the tagged scalar is null
        }
    }
}


/// Materializes the float-slot null marker in the float result register: the canonical
/// [`NULL_SENTINEL`] word reinterpreted as an IEEE-754 double.
///
/// `0x7fff_ffff_ffff_fffe` has an all-ones exponent, its mantissa MSB set, and a non-zero
/// remaining payload, so as a double it is a *quiet NaN* — no ordinary float arithmetic
/// produces it, and it differs from PHP's own `NAN` constant (`0x7ff8_0000_0000_0000`), so an
/// array element that genuinely stores `NAN` still reads back as a hit and never as a miss.
/// Reusing `NULL_SENTINEL` keeps float slots on the same in-band marker word that every other
/// unboxed scalar slot already uses instead of inventing a third null mechanism.
///
/// Only *silent* element reads (the ones behind `??`, `isset()` and `empty()`) may emit this;
/// a warned read keeps materializing `0.0` so a plain `$a[$missing]` does not start rendering
/// as `NAN` in value position. Clobbers the secondary scratch register.
pub(crate) fn emit_float_null_sentinel(emitter: &mut Emitter) {
    let scratch = super::abi::secondary_scratch_reg(emitter);
    super::abi::emit_load_int_immediate(emitter, scratch, NULL_SENTINEL);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("fmov d0, {}", scratch));              // reinterpret the in-band null sentinel word as the float miss marker
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("movq xmm0, {}", scratch));            // reinterpret the in-band null sentinel word as the float miss marker
        }
    }
}

/// Copies the raw bits of the float result register into the integer result register so a
/// caller can compare them against [`NULL_SENTINEL`] exactly. A bit comparison is required
/// here: float compare instructions report the sentinel NaN as *unordered*, not equal.
pub(crate) fn emit_float_result_bits_to_int_result(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("fmov x0, d0");                                 // move the float payload bits where the sentinel comparison can see them
        }
        Arch::X86_64 => {
            emitter.instruction("movq rax, xmm0");                              // move the float payload bits where the sentinel comparison can see them
        }
    }
}

/// High 32 bits of the x86_64 uniform heap-header kind word (`"ELPH"` in ASCII bytes
/// `0x45 0x4C 0x50 0x48`). Every x86_64 allocation is stamped with this marker; the
/// refcount and free helpers ignore pointers whose header does not carry it, so an
/// emitter that stamps a different value silently opts its objects out of refcounting.
///
/// Checkers must compare against this constant. Stampers must build the full kind word
/// through [`x86_64_heap_kind_word`] instead of hand-typing the concatenated immediate.
pub(crate) const X86_64_HEAP_MAGIC_HI32: u64 = 0x454C5048;

/// Value written into a heap block's REFCOUNT word while the block sits on the ordered free
/// list or in a small bin, on every target.
///
/// A parked block used to be marked by a refcount of ZERO, which a live block being released
/// also carries — so nothing could tell "this block is already free" from "this block is being
/// freed now". Detecting a double free therefore meant SCANNING the bin chain for the block on
/// every small free, and that scan is what `--web`'s heap guard does. Measured on the compiled
/// Symfony fixture it was **76.3% of `__rt_heap_free`'s self time and ~13% of the whole
/// request**, because the chain grows with every small block the request frees.
///
/// An explicit mark answers the same question with one compare. It is also a STRONGER
/// validation than `refcount == 0` for the allocator's reuse check: arbitrary bytes that happen
/// to land inside the arena are far less likely to spell this value than to be zero.
///
/// The value must not be reachable as a real refcount. Refcounts are small and bit 31 is the
/// destruction-in-progress flag, so a count near 0x72EE_F2EE is unreachable in a 8 MB arena
/// where every live block needs at least 16 bytes.
pub(crate) const HEAP_FREE_REFCOUNT_MARK: u32 = 0xF2EE_F2EE;

/// Builds the full x86_64 heap-header kind word: magic in the high 32 bits and `low_bits`
/// in the low 32 bits. `low_bits` is the packed kind/COW/value_type field (plain kinds such
/// as `1`/`4`/`5`/`6`, or wider encodings such as `0x8003` / `0x80ff` / `0x8702`). Pass `0`
/// when only the magic marker should be materialised (as in `__rt_heap_alloc` before the
/// caller fills the kind). Emitters must use this instead of a hand-typed literal — a
/// transposed magic assembles fine but makes every refcount operation on the stamped object
/// a silent no-op (issue #482).
pub(crate) fn x86_64_heap_kind_word(low_bits: u32) -> u64 {
    (X86_64_HEAP_MAGIC_HI32 << 32) | u64::from(low_bits)
}

/// Byte offset of the ordinary declared Throwable line property.
///
/// Keeping this separate from the code property's high word makes protected
/// property writes, reflection, intrinsic getters and generated errors agree.
///
/// PHP records the line where a Throwable is CONSTRUCTED, so every emitter that allocates this
/// payload must write the slot — `__rt_heap_alloc` recycles blocks without zeroing them, and an
/// unwritten slot hands `Throwable::getLine()` the previous owner's bytes. Emitters that cannot
/// know the line write `0`, which the readers treat as "origin unknown" and omit.
///
/// Read by `Throwable::getLine()` in `lower_inst.rs` and by `__rt_report_uncaught_exception`.
pub(crate) const THROWABLE_CREATION_LINE_OFFSET: u64 = super::throwable_layout::LINE_OFFSET as u64;

/// Marks a creation line as belonging to tokenizer input with an explicitly empty filename.
/// Normal source spans are u32, so their creation-line values never set this bit.
/// Keeping this flag in the metadata word also preserves it through object cloning.
pub(crate) const THROWABLE_SCANNED_LOCATION_FLAG: u64 = 1 << 63;

/// Records the prepared CALL SITE as a freshly allocated Throwable's creation location.
///
/// A throw raised by a runtime builtin is created at the call that reached it:
/// `prepare_call_site` published that line into `_php_diagnostic_line` immediately before the
/// builtin ran, and php names it in the uncaught report (`... in <file> on line N`) exactly as it
/// names a user `new`. A zero line — no prepared call site — stays unknown instead of inventing
/// an origin. The scratch register is preserved on the stack, so callers may keep their own
/// scratch state live across this store.
pub(crate) fn emit_throwable_creation_line_from_call_site(emitter: &mut Emitter, payload_reg: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x9, x10, [sp, #-16]!");                    // preserve scratch across the call-site load
            super::abi::emit_load_symbol_to_reg(emitter, "x9", "_php_diagnostic_line", 0);
            emitter.instruction(&format!(
                "str x9, [{}, #{}]",
                payload_reg, THROWABLE_CREATION_LINE_OFFSET
            ));                                                                 // the builtin's call site is this Throwable's creation line
            emitter.instruction("ldp x9, x10, [sp], #16");                      // restore scratch
        }
        Arch::X86_64 => {
            emitter.instruction("push r11");                                    // preserve scratch across the call-site load
            super::abi::emit_load_symbol_to_reg(emitter, "r11", "_php_diagnostic_line", 0);
            emitter.instruction(&format!(
                "mov QWORD PTR [{} + {}], r11",
                payload_reg, THROWABLE_CREATION_LINE_OFFSET
            ));                                                                 // the builtin's call site is this Throwable's creation line
            emitter.instruction("pop r11");                                     // restore scratch
        }
    }
}

/// Clears the creation-line slot of a freshly allocated Throwable payload in `payload_reg`.
///
/// For the emitters that synthesize a Throwable with no user `new` behind it — an
/// `ArithmeticError` from a division, a `ValueError` from a clamp, a `TypeError` from an argument
/// check — there is no source line to record, and PHP would report the internal call site rather
/// than anything these emitters know. Writing zero says "unknown" explicitly; leaving the slot
/// untouched would let recycled heap bytes read back as a plausible-looking line number.
pub(crate) fn emit_throwable_creation_line_unknown(emitter: &mut Emitter, payload_reg: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!(
            "str xzr, [{}, #{}]",
            payload_reg, THROWABLE_CREATION_LINE_OFFSET
        )),                                                                     // no user `new` behind this Throwable: the creation line is unknown
        Arch::X86_64 => emitter.instruction(&format!(
            "mov QWORD PTR [{} + {}], 0",
            payload_reg, THROWABLE_CREATION_LINE_OFFSET
        )),                                                                     // no user `new` behind this Throwable: the creation line is unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks the canonical null sentinel bit pattern shared by every producer and consumer.
    #[test]
    fn null_sentinel_constant_value() {
        assert_eq!(NULL_SENTINEL, 0x7fff_ffff_ffff_fffe_u64 as i64);
        assert_eq!(NULL_SENTINEL, i64::MAX - 1);
    }

    /// Locks the float reading of the null sentinel: it must be a quiet NaN (so no ordinary
    /// arithmetic result collides with it) and it must differ from PHP's `NAN` constant (so a
    /// genuinely stored `NAN` element is never mistaken for a missing key).
    #[test]
    fn null_sentinel_reads_as_a_distinct_quiet_nan() {
        let sentinel = f64::from_bits(NULL_SENTINEL as u64);
        assert!(sentinel.is_nan(), "float miss marker must be a NaN");
        // Quiet NaN: mantissa MSB set.
        assert_ne!(NULL_SENTINEL as u64 & (1 << 51), 0, "must be a quiet NaN");
        assert_ne!(
            NULL_SENTINEL as u64,
            f64::NAN.to_bits(),
            "must not collide with the canonical NAN a PHP program can store"
        );
    }

    /// Locks the uninitialized-typed-property sentinel bit pattern used in property metadata.
    #[test]
    fn uninitialized_property_sentinel_constant_value() {
        assert_eq!(
            UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
            0x7fff_ffff_ffff_fffd_u64 as i64
        );
        assert_eq!(UNINITIALIZED_TYPED_PROPERTY_SENTINEL, i64::MAX - 2);
    }

    /// Verifies the x86_64 heap kind word carries the canonical magic ("ELPH") in the
    /// high word and arbitrary low bits — including wide COW/kind encodings.
    #[test]
    fn test_x86_64_heap_kind_word_layout() {
        assert_eq!(x86_64_heap_kind_word(6), 0x454C_5048_0000_0006);
        assert_eq!(x86_64_heap_kind_word(4), 0x454C_5048_0000_0004);
        assert_eq!(x86_64_heap_kind_word(0), 0x454C_5048_0000_0000);
        assert_eq!(x86_64_heap_kind_word(0x8003), 0x454C_5048_0000_8003);
        assert_eq!(x86_64_heap_kind_word(0x8702), 0x454C_5048_0000_8702);
        // Transposed "EHPL" built from bytes so this test source never embeds that hex.
        let transposed_hi =
            u64::from(u32::from_be_bytes([b'E', b'H', b'P', b'L']));
        assert_ne!(x86_64_heap_kind_word(6) >> 32, transposed_hi, "transposed magic");
    }

    /// Repo lint: no emitter may hand-type the transposed heap magic again.
    #[test]
    fn test_no_transposed_heap_magic_in_source() {
        let needle = ["0x4548", "504c"].concat();
        let hits = scan_src_for_normalized_needle(&needle);
        assert!(
            hits.is_empty(),
            "transposed x86_64 heap magic found in: {hits:?}"
        );
    }

    /// Repo lint: the canonical heap magic lives only in this module — no local copies,
    /// and no hand-typed canonical-magic immediates outside documentation comments.
    #[test]
    fn test_heap_magic_only_defined_in_sentinels() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut local_consts = Vec::new();
        let mut hardcoded_immediates = Vec::new();
        scan_heap_magic_policy(&src, &mut local_consts, &mut hardcoded_immediates);
        assert!(
            local_consts.is_empty(),
            "local X86_64_HEAP_MAGIC_HI32 copies found in: {local_consts:?}"
        );
        assert!(
            hardcoded_immediates.is_empty(),
            "hand-typed canonical heap-magic immediates found in: {hardcoded_immediates:?}"
        );
    }

    /// Walks `src/` looking for a normalized hex needle; returns matching file paths.
    fn scan_src_for_normalized_needle(needle: &str) -> Vec<String> {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut hits = Vec::new();
        scan_normalized(&src, needle, &mut hits);
        hits
    }

    /// Recursively scans Rust sources for a normalized (lowercase, underscore-stripped) needle.
    fn scan_normalized(dir: &std::path::Path, needle: &str, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                scan_normalized(&path, needle, hits);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let body = std::fs::read_to_string(&path).expect("readable source");
                let normalized = body.to_lowercase().replace('_', "");
                if normalized.contains(needle) {
                    hits.push(path.display().to_string());
                }
            }
        }
    }

    /// Recursively enforces the single-source heap-magic policy outside this module.
    fn scan_heap_magic_policy(
        dir: &std::path::Path,
        local_consts: &mut Vec<String>,
        hardcoded_immediates: &mut Vec<String>,
    ) {
        for entry in std::fs::read_dir(dir).expect("readable src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                scan_heap_magic_policy(&path, local_consts, hardcoded_immediates);
                continue;
            }
            if !path.extension().is_some_and(|e| e == "rs") {
                continue;
            }
            if path.ends_with("codegen_support/sentinels.rs") {
                continue;
            }
            let body = std::fs::read_to_string(&path).expect("readable source");
            if body.contains("const X86_64_HEAP_MAGIC_HI32") {
                local_consts.push(path.display().to_string());
            }
            for (idx, line) in body.lines().enumerate() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") || trimmed.starts_with("///") {
                    continue;
                }
                let code = match line.find("//") {
                    Some(pos) => &line[..pos],
                    None => line,
                };
                let normalized = code.to_lowercase().replace('_', "");
                let magic = ["0x454c", "5048"].concat();
                if normalized.contains(&magic) {
                    hardcoded_immediates
                        .push(format!("{}:{}", path.display(), idx + 1));
                }
            }
        }
    }
}

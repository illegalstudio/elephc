//! Purpose:
//! Keeps compiler null-representation policy and thin compatibility adapters for
//! physical sentinel and tagged-scalar protocols owned by Memoir.
//!
//! Called from:
//! - `crate::codegen` emitters that produce or detect sentinel-encoded or tagged null values.
//! - Legacy compiler consumers that have not yet adopted Memoir's physical helper paths directly.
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
//! - Uniform heap kinds and their uniqueness gate live in `elephc-memoir::layout`.
//! - The compact Throwable payload's creation-line slot lives here for the same reason as the
//!   heap-header word: it is written by a dozen emitters across `codegen` and read by the runtime
//!   emitters in `codegen_support::runtime`, which cannot see `codegen`. Every allocator of that
//!   payload must write the slot, since `__rt_heap_alloc` recycles blocks without zeroing them.

use std::cell::Cell;

use super::emit::Emitter;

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

/// Returns true when the active compilation uses the tagged null representation.
pub(crate) fn null_repr_is_tagged() -> bool {
    NULL_REPR.with(|cell| cell.get()) == NullRepr::Tagged
}

/// In-band null marker for unboxed scalar slots: `0x7fff_ffff_ffff_fffe` (= `PHP_INT_MAX - 1`).
pub(crate) use elephc_memoir::layout::NULL_SENTINEL;

/// Marker stored in a typed property's metadata word while the property is uninitialized:
/// `0x7fff_ffff_ffff_fffd` (= `PHP_INT_MAX - 2`).
pub(crate) use elephc_memoir::values::property_descriptor::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;

/// Runtime value tag carried by a tagged scalar holding a PHP int (matches
/// `runtime_value_tag(PhpType::Int)`).
pub(crate) use elephc_memoir::values::scalar_storage::TAGGED_SCALAR_TAG_INT;

/// Runtime value tag carried by a tagged scalar holding PHP null (matches
/// `runtime_value_tag(PhpType::Void)`).
pub(crate) use elephc_memoir::values::scalar_storage::TAGGED_SCALAR_TAG_NULL;

/// Rewrites a pointer-word array layout in `tag_reg` to the PHP value its word stands for.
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
    elephc_memoir::values::scalar_storage::emit_normalize_pointer_word_tag(
        emitter,
        tag_reg,
        lo_reg,
        scratch_reg,
        done_label,
    );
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
pub(crate) use elephc_memoir::values::property_descriptor::TAGGED_SCALAR_PROPERTY_TAG;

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
pub(crate) use elephc_memoir::values::property_descriptor::FALSE_ONLY_BIT as SERPROP_FALSE_ONLY_BIT;

/// Property descriptor rows preserve the payload tag and mark a native reference-cell slot.
pub(crate) use elephc_memoir::values::property_descriptor::SERIALIZED_REFERENCE_FLAG as SERPROP_REFERENCE_PROPERTY_FLAG;
/// Serialization rows mark unconstrained Mixed cells that can share a canonical PHP wrapper.
pub(crate) use elephc_memoir::values::property_descriptor::SERIALIZED_MIXED_REFERENCE_FLAG as SERPROP_MIXED_REFERENCE_PROPERTY_FLAG;
/// Property metadata authenticates an owned scalar cell that may adopt a canonical PHP wrapper.
pub(crate) use elephc_memoir::values::property_descriptor::CANONICAL_SCALAR_FLAG as CANONICAL_SCALAR_PROPERTY_FLAG;

/// JSON property descriptors preserve the payload tag and mark an indirect reference cell.
pub(crate) use elephc_memoir::values::property_descriptor::JSON_REFERENCE_FLAG as JSON_REFERENCE_PROPERTY_FLAG;
/// JSON omits declared properties whose native initialization marker is still unset.
pub(crate) use elephc_memoir::values::property_descriptor::JSON_DECLARED_FLAG as JSON_DECLARED_PROPERTY_FLAG;

/// Returns the register holding a tagged scalar's tag word; the payload word lives in the
/// integer result register. AArch64: `x1`. x86_64: `rdx` (mirrors the `Str` second word).
pub(crate) fn tagged_scalar_tag_reg(emitter: &Emitter) -> &'static str {
    elephc_memoir::values::scalar_storage::tagged_scalar_tag_reg(emitter)
}

/// Materializes PHP null as a tagged scalar: the canonical null payload word plus the null
/// tag in the tag register. The payload uses `NULL_SENTINEL` (not zero) so boxing a tagged
/// null into a Mixed cell produces exactly the same `{tag 8, sentinel payload}` words as the
/// legacy boxed null — `__rt_mixed_strict_eq` compares payload words even for the null tag.
pub(crate) fn emit_tagged_scalar_null(emitter: &mut Emitter) {
    elephc_memoir::values::scalar_storage::emit_tagged_scalar_null(emitter);
}

/// Tags the integer currently in the result register as a non-null tagged scalar by loading
/// the int tag into the tag register. The payload word is left untouched.
pub(crate) fn emit_tagged_scalar_from_int_result(emitter: &mut Emitter) {
    elephc_memoir::values::scalar_storage::emit_tagged_scalar_from_int_result(emitter);
}

/// Branches to `label` when the container pointer in `value_reg` represents PHP null:
/// either a zero pointer or the in-band `NULL_SENTINEL` that missed reads of refcounted
/// slots materialize. Clobbers `scratch_reg` with the sentinel bit pattern. Used to keep
/// container reads from dereferencing a null/sentinel receiver (issue #526).
pub(crate) use elephc_memoir::layout::emit_branch_if_null_container;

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
    elephc_memoir::values::scalar_storage::emit_normalize_null_container_to_zero(
        emitter,
        value_reg,
        scratch_reg,
    );
}

/// Branches to `label` when the tagged scalar in the result registers is PHP null
/// (tag register == null tag).
pub(crate) fn emit_branch_if_tagged_scalar_null(emitter: &mut Emitter, label: &str) {
    elephc_memoir::values::scalar_storage::emit_branch_if_tagged_scalar_null(emitter, label);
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
    elephc_memoir::values::property_descriptor::emit_resolve_tagged_scalar_tag(
        emitter,
        tag_reg,
        high_word_reg,
    );
}

/// Narrows the tagged scalar in the result registers to a plain int, coercing null to zero
/// (PHP `(int)null === 0`). Leaves the int payload in the integer result register.
pub(crate) fn emit_tagged_scalar_to_int_null_as_zero(emitter: &mut Emitter) {
    elephc_memoir::values::scalar_storage::emit_tagged_scalar_to_int_null_as_zero(emitter);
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
    elephc_memoir::values::scalar_storage::emit_float_null_sentinel(emitter);
}

/// Copies the raw bits of the float result register into the integer result register so a
/// caller can compare them against [`NULL_SENTINEL`] exactly. A bit comparison is required
/// here: float compare instructions report the sentinel NaN as *unordered*, not equal.
pub(crate) fn emit_float_result_bits_to_int_result(emitter: &mut Emitter) {
    elephc_memoir::values::scalar_storage::emit_float_result_bits_to_int_result(emitter);
}

/// Builds the full x86_64 heap-header kind word: magic in the high 32 bits and `low_bits`
/// in the low 32 bits. `low_bits` is the packed kind/COW/value_type field (plain kinds such
/// as `1`/`4`/`5`/`6`, or wider encodings such as `0x8003` / `0x80ff` / `0x8702`). Pass `0`
/// when only the magic marker should be materialised (as in `__rt_heap_alloc` before the
/// caller fills the kind). Emitters must use this instead of a hand-typed literal — a
/// transposed magic assembles fine but makes every refcount operation on the stamped object
/// a silent no-op (issue #482).
#[cfg(test)]
pub(crate) use elephc_memoir::layout::x86_64_heap_kind_word;

/// Byte offset of the creation line inside the 56-byte compact Throwable payload.
///
/// The payload is `class_id@0`, `message ptr@8`, `message len@16`, `code@24`, `previous@40`;
/// offset 32 was the one word never written, so the line fits without growing the allocation or
/// disturbing any existing reader.
///
/// PHP records the line where a Throwable is CONSTRUCTED, so every emitter that allocates this
/// payload must write the slot — `__rt_heap_alloc` recycles blocks without zeroing them, and an
/// unwritten slot hands `Throwable::getLine()` the previous owner's bytes. Emitters that cannot
/// know the line write `0`, which the readers treat as "origin unknown" and omit.
///
/// Read by `Throwable::getLine()` in `lower_inst.rs` and by `__rt_report_uncaught_exception`.
pub(crate) use elephc_memoir::values::throwable_storage::CREATION_LINE_OFFSET as THROWABLE_CREATION_LINE_OFFSET;

/// Marks a creation line as belonging to tokenizer input with an explicitly empty filename.
/// Normal source spans are u32, so their creation-line values never set this bit.
/// Keeping this flag in the metadata word also preserves it through object cloning.
pub(crate) use elephc_memoir::values::throwable_storage::SCANNED_LOCATION_FLAG as THROWABLE_SCANNED_LOCATION_FLAG;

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
pub(crate) use elephc_memoir::values::throwable_storage::emit_throwable_creation_line_unknown;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// x86_64 prepares the zero replacement before comparing the tagged-scalar null tag, so
    /// the conditional move still observes the comparison instead of the zeroing instruction.
    #[test]
    fn tagged_scalar_int_cast_preserves_x86_64_comparison_flags() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit_tagged_scalar_to_int_null_as_zero(&mut emitter);
        let asm = emitter.output();
        let zero = asm.find("xor r11, r11").expect("zero replacement");
        let compare = asm.find("cmp rdx, 8").expect("null-tag comparison");
        let select = asm.find("cmove rax, r11").expect("conditional null replacement");
        assert!(zero < compare && compare < select, "{asm}");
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

    /// Repo lint: the canonical heap magic lives only in Memoir layout, with no local copies,
    /// and no hand-typed canonical-magic immediates outside documentation comments.
    #[test]
    fn test_heap_magic_only_defined_in_memoir_layout() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut local_consts = Vec::new();
        let mut hardcoded_immediates = Vec::new();
        scan_heap_magic_policy(&src, &mut local_consts, &mut hardcoded_immediates);
        let memoir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/elephc-memoir/src");
        scan_heap_magic_policy(&memoir, &mut local_consts, &mut hardcoded_immediates);
        assert!(
            local_consts.is_empty(),
            "local X86_64_HEAP_MAGIC_HI32 copies found in: {local_consts:?}"
        );
        assert!(
            hardcoded_immediates.is_empty(),
            "hand-typed canonical heap-magic immediates found in: {hardcoded_immediates:?}"
        );
    }

    /// Searches compiler and Memoir sources for a normalized heap-header needle.
    fn scan_src_for_normalized_needle(needle: &str) -> Vec<String> {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut hits = Vec::new();
        scan_normalized(&src, needle, &mut hits);
        let memoir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/elephc-memoir/src");
        scan_normalized(&memoir, needle, &mut hits);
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
            if path.ends_with("codegen_support/sentinels.rs")
                || path.ends_with("crates/elephc-memoir/src/layout.rs")
            {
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

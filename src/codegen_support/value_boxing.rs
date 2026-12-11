//! Purpose:
//! Shared emitters for boxing PHP values into runtime `Mixed` cells.
//! Keeps ABI register shuffling and ownership-transfer boxing outside AST-specific codegen.
//!
//! Called from:
//! - `crate::codegen` EIR lowerers and `crate::codegen_support` helper emitters.
//!
//! Key details:
//! - Tag values and payload register conventions must match `__rt_mixed_from_value`.
//! - `container_value_tag()` is the tag stored for an array or hash element: pointer words use
//!   `ArrayValueType::POINTER_WORD` instead of the integer tag a boxed pointer takes.
//! - Memoir owns the matching unbox result ABI and every physical boxing transaction.
//! - Owned boxing paths transfer or release references without double-freeing payloads.
//! - Mixed-element indexed arrays may contain promoted hash storage, so boxing probes their kind.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::abi;
use crate::types::PhpType;
use elephc_memoir::ValueTag;

/// Maps one compiler PHP type to Memoir's canonical runtime value tag.
pub(crate) fn runtime_value_tag(ty: &PhpType) -> ValueTag {
    match ty {
        PhpType::Int => ValueTag::INT,
        PhpType::Str => ValueTag::STRING,
        PhpType::Float => ValueTag::FLOAT,
        PhpType::Bool | PhpType::False => ValueTag::BOOL,
        PhpType::Array(_) => ValueTag::INDEXED_ARRAY,
        PhpType::AssocArray { .. } => ValueTag::ASSOC_ARRAY,
        PhpType::Object(_) => ValueTag::OBJECT,
        PhpType::Mixed | PhpType::DeclaredCallable => ValueTag::MIXED,
        PhpType::Union(_) => ValueTag::MIXED,
        PhpType::Iterable => ValueTag::MIXED,
        PhpType::Void => ValueTag::NULL,
        PhpType::Resource(_) => ValueTag::RESOURCE,
        PhpType::Callable => ValueTag::CALLABLE,
        PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) | PhpType::Never | PhpType::Narrow(_) => ValueTag::INT,
        PhpType::TaggedScalar => {
            unreachable!("TaggedScalar carries its runtime tag in the tag register, not a static tag")
        }
    }
}

/// Returns the runtime value tag an indexed-array header or hash entry records for an element of
/// type `ty`.
///
/// A pointer element (`ptr<T>` or `?ptr<T>`) is stored as its raw word under
/// `ArrayValueType::POINTER_WORD`, so dynamic readers show the null pointer as PHP null rather than
/// integer 0. Every other type uses `runtime_value_tag`.
pub(crate) fn container_value_tag(ty: &PhpType) -> elephc_memoir::ArrayValueType {
    if matches!(ty.codegen_repr(), PhpType::Pointer(_)) {
        elephc_memoir::ArrayValueType::POINTER_WORD
    } else {
        runtime_value_tag(ty).into()
    }
}

/// Boxes raw register-based value components into a runtime Mixed cell via __rt_mixed_from_value.
pub(crate) fn emit_box_runtime_payload_as_mixed(
    emitter: &mut Emitter,
    value_tag_reg: &str,
    value_lo_reg: &str,
    value_hi_reg: &str,
) {
    elephc_memoir::values::mixed_boxing::emit_payload(
        emitter,
        value_tag_reg,
        value_lo_reg,
        value_hi_reg,
    );
}

/// Boxes the current expression result in the ABI result registers into a runtime Mixed cell.
///
/// The match is on the REPRESENTATION, not on the declared type, and that is the whole fix: a
/// declared union is usually already a boxed Mixed and needs nothing, but `int|null` is not —
/// with the default tagged null representation it is an unboxed two-word `{payload, tag}` pair.
/// Matching the DECLARED `PhpType::Union(_)` caught it before `PhpType::TaggedScalar` could and
/// emitted NOTHING, so the callee read the raw payload as a Mixed pointer and the caller's own
/// `__rt_decref_mixed` ran on the integer: `var_export($nullableInt)` segfaulted (#1040).
///
/// `codegen_repr()` never returns a `Union`, so that half of the first arm is now unreachable. It
/// is kept because the arm states the contract — "already boxed, nothing to do" — and a future
/// representation could map a union to itself; the comment says so rather than letting the next
/// reader infer a live branch, which is how the original bug hid.
///
/// Pass the value's declared type when it is a `?ptr<T>`: its codegen form is the bare pointer,
/// and only the declared union says that address 0 is PHP null. A plain `ptr` boxes as its
/// integer address, 0 included (a null `ptr` is not PHP null).
pub(crate) fn emit_box_current_value_as_mixed(emitter: &mut Emitter, ty: &PhpType) {
    if crate::types::is_nullable_pointer_type(ty) {
        elephc_memoir::values::mixed_boxing::emit_nullable_pointer(emitter);
        return;
    }
    match &ty.codegen_repr() {
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) => {}
        PhpType::Iterable => emit_box_dynamic_container_as_mixed(emitter, elephc_memoir::layout::OBJECT_KIND),
        PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed => {
            emit_box_dynamic_container_as_mixed(emitter, elephc_memoir::layout::HASH_KIND);
        }
        PhpType::TaggedScalar => elephc_memoir::values::mixed_boxing::emit_tagged_scalar(emitter),
        PhpType::Int
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never
        | PhpType::Narrow(_)
        | PhpType::Resource(_) => elephc_memoir::values::mixed_boxing::emit_scalar(
            emitter,
            runtime_value_tag(ty),
        ),
        PhpType::Float => elephc_memoir::values::mixed_boxing::emit_float(emitter),
        PhpType::Str => elephc_memoir::values::mixed_boxing::emit_string(emitter),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) => {
            elephc_memoir::values::mixed_boxing::emit_pointer(emitter, runtime_value_tag(ty));
        }
        PhpType::Callable => elephc_memoir::values::mixed_boxing::emit_pointer(
            emitter,
            elephc_memoir::ValueTag::CALLABLE,
        ),
        PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) => {
            elephc_memoir::values::mixed_boxing::emit_pointer(
                emitter,
                elephc_memoir::ValueTag::INT,
            );
        }
    }
}

/// Releases the pushed temporary refcounted value after an array push operation.
pub(crate) fn emit_release_pushed_refcounted_temp_after_array_push(
    emitter: &mut Emitter,
    ty: &PhpType,
) {
    if !ty.is_refcounted() {
        return;
    }

    elephc_memoir::temporary_owners::emit_retire_stacked_owner_preserving_result(
        emitter,
        |emitter| abi::emit_decref_if_refcounted(emitter, ty),
    );
}

/// Boxes a compiled PHP return according to its private owner marker.
///
/// Newly allocated cells publish an owned result. Already boxed returns keep
/// their original marker, and native C intrinsics must not use this helper.
pub(crate) fn emit_box_current_php_return_as_mixed(
    emitter: &mut Emitter,
    ty: &PhpType,
    owned_label: &str,
    done_label: &str,
) {
    let representation = ty.codegen_repr();
    if matches!(representation, PhpType::Mixed | PhpType::Union(_)) { return; }
    if representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable) {
        abi::emit_branch_if_php_return_owned(emitter, owned_label);
        emit_box_current_value_as_mixed(emitter, ty);
        abi::emit_jump(emitter, done_label);
        emitter.label(owned_label);
        if representation == PhpType::Str {
            // Fresh string helpers may use concat scratch. Persist first, then
            // validating release retires only an actual heap allocation. Claim
            // transient concat storage so persistence duplicates rather than
            // adopting the exact block that the original owner will release.
            elephc_memoir::values::mixed_boxing::emit_claimed_string_box_then_retire(
                emitter,
                |emitter| emit_box_current_value_as_mixed(emitter, ty),
            );
        } else {
            emit_box_current_owned_value_as_mixed(emitter, ty);
        }
        emitter.label(done_label);
    } else {
        emit_box_current_value_as_mixed(emitter, ty);
    }
    abi::emit_php_return_status(emitter, true);
}

/// Boxes an owned current result into Mixed and releases the original owner afterward.
pub(crate) fn emit_box_current_owned_value_as_mixed(emitter: &mut Emitter, ty: &PhpType) {
    match ty {
        PhpType::Str => emit_box_current_owned_string_as_mixed(emitter),
        PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Object(_)
        | PhpType::Callable => {
            emit_box_current_owned_refcounted_as_mixed_for_container(emitter, ty);
        }
        _ => emit_box_current_value_as_mixed(emitter, ty),
    }
}

/// Transfers the owned string result into a freshly allocated Mixed string cell.
fn emit_box_current_owned_string_as_mixed(emitter: &mut Emitter) {
    elephc_memoir::values::owned_payload::emit_owned_string(emitter);
}

/// Boxes an owned refcounted value into a Mixed cell, then releases the original owner.
fn emit_box_current_owned_refcounted_as_mixed_for_container(emitter: &mut Emitter, ty: &PhpType) {
    elephc_memoir::values::mixed_boxing::emit_box_then_retire_original(
        emitter,
        |emitter| emit_box_current_value_as_mixed(emitter, ty),
        |emitter| abi::emit_decref_if_refcounted(emitter, ty),
    );
}

/// Boxes a dynamically shaped container, accepting arrays through kind 3 and iterables through kind 4.
fn emit_box_dynamic_container_as_mixed(emitter: &mut Emitter, maximum_kind: elephc_memoir::HeapKind) {
    elephc_memoir::values::mixed_boxing::emit_dynamic_container(emitter, maximum_kind);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Memoir selects the native null constructor arguments for ordinary and tail calls.
    #[test]
    fn mixed_null_boxing_uses_the_same_abi_for_calls_and_tail_calls() {
        use elephc_memoir::values::mixed_boxing;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            mixed_boxing::emit_null(&mut emitter);
            mixed_boxing::emit_tail_null(&mut emitter);
            let assembly = emitter.output();
            let (arguments, calls) = if name == "linux-x86_64" {
                (["mov eax, 8", "xor edi, edi", "xor esi, esi"], ["call", "jmp"])
            } else {
                (["mov x0, #8", "mov x1, xzr", "mov x2, xzr"], ["bl", "b"])
            };
            for argument in arguments {
                assert_eq!(assembly.matches(argument).count(), 2, "{name}: {assembly}");
            }
            for call in calls {
                assert_eq!(assembly.matches(&format!(" {call} __rt_mixed_from_value")).count(), 1,
                    "{name}: {assembly}");
            }
        }
    }

    /// Mixed-element array boxing preserves runtime hash promotion without accepting object storage.
    #[test]
    fn mixed_element_array_boxing_uses_the_actual_container_kind() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for owned in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                let ty = PhpType::Array(Box::new(PhpType::Mixed));
                if owned {
                    emit_box_current_owned_value_as_mixed(&mut emitter, &ty);
                } else {
                    emit_box_current_value_as_mixed(&mut emitter, &ty);
                }
                let asm = emitter.output();
                assert!(asm.contains("__rt_heap_kind"), "{name}, owned={owned}");
                let guard = if name == "linux-x86_64" {
                    ["sub r10, 2", "cmp r10, 1", "cmova rax, r11"]
                } else {
                    ["sub x10, x9, #2", "cmp x10, #1", "csel x0, x0, x10, ls"]
                };
                for instruction in guard {
                    assert!(asm.contains(instruction), "{name}, owned={owned}: {asm}");
                }
                assert_eq!(asm.matches("__rt_mixed_from_value").count(), 1, "{name}");
            }
            let mut scalar_array = Emitter::new(Target::parse(name).unwrap());
            emit_box_current_value_as_mixed(&mut scalar_array, &PhpType::Array(Box::new(PhpType::Int)));
            assert!(!scalar_array.output().contains("__rt_heap_kind"), "{name}");
        }
    }

    /// Memoir preserves the value-shape owner while retiring claimed and stacked sources.
    #[test]
    fn boxing_owner_retirement_transactions_are_target_complete() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut string = Emitter::new(Target::parse(name).unwrap());
            emit_box_current_php_return_as_mixed(
                &mut string,
                &PhpType::Str,
                "__test_owned_string",
                "__test_string_done",
            );
            let assembly = string.output();
            let owned = assembly.split_once("__test_owned_string:").unwrap().1;
            assert!(
                owned.find(elephc_memoir::values::mixed_boxing::CLAIM_STRING_OWNER_HELPER).unwrap()
                    < owned.find("__rt_mixed_from_value").unwrap(),
                "{name}"
            );
            assert!(
                owned.find("__rt_mixed_from_value").unwrap()
                    < owned.find(elephc_memoir::values::mixed_boxing::RETIRE_STRING_OWNER_HELPER).unwrap(),
                "{name}"
            );
            let preserved_owner = if name == "linux-x86_64" {
                "sub rsp, 16\n    mov QWORD PTR [rsp], rax"
            } else {
                "str x1, [sp, #-16]!"
            };
            assert!(owned.contains(preserved_owner), "{name}: {owned}");

            let mut stacked = Emitter::new(Target::parse(name).unwrap());
            emit_release_pushed_refcounted_temp_after_array_push(&mut stacked, &PhpType::Mixed);
            let assembly = stacked.output();
            assert_eq!(assembly.matches("__rt_decref_mixed").count(), 1, "{name}: {assembly}");
            assert!(assembly.contains(if name == "linux-x86_64" {
                "mov rax, QWORD PTR [rsp + 16]"
            } else {
                "ldr x0, [sp, #16]"
            }), "{name}: {assembly}");
        }
    }
}

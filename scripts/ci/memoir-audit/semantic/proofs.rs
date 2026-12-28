//! Purpose: verify the actual Memoir registry and handle representation.
//! Called from: prove.sh appends these checks to the private registry module.
//! Key details: full-width symbolic inputs, bounded to one registry slot.

/// Every encodable pair maps to a positive tagged handle and decodes exactly.
#[kani::proof]
fn handle_round_trip() {
    let index: u32 = kani::any();
    let generation: u32 = kani::any();
    kani::assume(index < EVAL_BUFFER_INDEX_TAG);
    kani::assume(generation > 0 && generation <= EVAL_BUFFER_MAX_GENERATION);
    let handle = encode_handle(index, generation);
    assert!(handle > 0);
    assert_eq!(decode_handle(handle), Some((index, generation)));
}

/// A decoded handle always belongs to the eval namespace and is canonical.
#[kani::proof]
fn handle_canonical() {
    let handle: i64 = kani::any();
    if let Some((index, generation)) = decode_handle(handle) {
        assert!(index < EVAL_BUFFER_INDEX_TAG);
        assert!(generation > 0 && generation <= EVAL_BUFFER_MAX_GENERATION);
        assert_eq!(encode_handle(index, generation), handle);
    }
}

/// A retired slot cannot be removed twice or revalidate a stale generation.
#[kani::proof]
#[kani::unwind(6)]
fn retirement() {
    let generation: u32 = kani::any();
    kani::assume(generation > 0 && generation <= EVAL_BUFFER_MAX_GENERATION);
    let mut registry = EvalBufferRegistry::new();
    let payload: usize = kani::any();
    registry.slots.push(EvalBufferSlot {
        payload,
        length: 1,
        generation,
        live: true,
    });
    let old = encode_handle(0, generation);
    assert_eq!(registry.remove(old).unwrap().payload, payload);
    assert!(registry.remove(old).is_none());
    if generation < EVAL_BUFFER_MAX_GENERATION {
        let next = registry.insert(7, 2).unwrap();
        assert_eq!(decode_handle(next), Some((0, generation + 1)));
        assert_eq!(registry.resolve(next).unwrap().payload, 7);
    } else {
        assert!(registry.free.is_empty());
    }
    assert!(registry.resolve(old).is_none());
}

mod runtime_foreign_owner;

/// Count calls without freeing the harness-owned stack slot.
unsafe extern "C" fn count_release(count: *mut u8) {
    unsafe { *count += 1 };
}

/// Check both RAII and explicit handoff, including a rejected null input.
#[kani::proof]
fn foreign_owner() {
    use runtime_foreign_owner::ForeignOpaqueOwner;
    let mut calls = 0u8;
    let null: bool = kani::any();
    let pointer = if null {
        std::ptr::null_mut()
    } else {
        &mut calls as *mut u8
    };
    if let Some(owner) = ForeignOpaqueOwner::new(pointer, count_release) {
        assert!(!null);
        assert_eq!(owner.as_ptr(), pointer);
        if kani::any() {
            let raw = owner.into_raw();
            assert_eq!(calls, 0);
            unsafe { count_release(raw) }
        } else {
            drop(owner);
        }
        assert_eq!(calls, 1);
    } else {
        assert!(null);
        assert_eq!(calls, 0);
    }
}

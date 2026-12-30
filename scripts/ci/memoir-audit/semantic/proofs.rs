//! Purpose: verify the actual Memoir registry and handle representation.
//! Called from: prove.sh appends these checks to the private registry module.
//! Key details: full-width symbolic inputs, bounded to two registry slots.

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

/// Establish the base case and isolate the second slot under a symbolic deletion.
#[kani::proof]
#[kani::unwind(6)]
fn independent_slots() {
    let mut registry = EvalBufferRegistry::new();
    let first = registry.insert(11, 3).unwrap();
    let second = registry.insert(22, 7).unwrap();
    assert_eq!(decode_handle(first), Some((0, 1)));
    assert_eq!(decode_handle(second), Some((1, 1)));
    let (remove, keep) = if kani::any() { (first, second) } else { (second, first) };
    let before = registry.resolve(keep).unwrap();
    registry.remove(remove).unwrap();
    let next = registry.insert(33, 8).unwrap();
    assert!(registry.resolve(remove).is_none());
    assert_ne!(next, keep);
    assert_eq!(registry.resolve(next).unwrap().payload, 33);
    let after = registry.resolve(keep).unwrap();
    assert_eq!((after.payload, after.length), (before.payload, before.length));
    assert!(registry.free.is_empty());
}

/// Inductive step for slot zero. Every older generation stays invalid across
/// one complete reuse, including the terminal transition to permanent retirement.
#[kani::proof]
#[kani::unwind(6)]
fn generation_invariant() {
    let g: u32 = kani::any();
    let stale: u32 = kani::any();
    kani::assume(g > 0 && g <= EVAL_BUFFER_MAX_GENERATION && stale > 0 && stale <= g);
    let mut registry = EvalBufferRegistry::new();
    registry.slots.push(EvalBufferSlot { payload: 5, length: 1, generation: g, live: true });
    let old = encode_handle(0, stale);
    let current = encode_handle(0, g);
    assert_eq!(registry.resolve(old).is_some(), stale == g);
    registry.remove(current).unwrap();
    assert!(!registry.slots[0].live);
    assert_eq!(registry.slots[0].payload, 0);
    assert_eq!(registry.slots[0].length, 0);
    assert_eq!(registry.free.len(), usize::from(g < EVAL_BUFFER_MAX_GENERATION));
    let next = registry.insert(9, 2).unwrap();
    let index = u32::from(g == EVAL_BUFFER_MAX_GENERATION);
    assert_eq!(decode_handle(next), Some((index, if index == 0 { g + 1 } else { 1 })));
    assert!(registry.free.is_empty());
    assert!(registry.remove(old).is_none());
    assert!(registry.resolve(current).is_none());
    assert_eq!(registry.resolve(next).unwrap().length, 2);
}

/// Any unrelated bit pattern must leave both the live slot and the recycle list intact.
#[kani::proof]
#[kani::unwind(6)]
fn unrelated_handle_is_inert() {
    let mut registry = EvalBufferRegistry::new();
    let handle = registry.insert(11, 3).unwrap();
    let candidate: i64 = kani::any();
    kani::assume(candidate != handle);
    assert!(registry.remove(candidate).is_none());
    assert!(registry.free.is_empty());
    assert_eq!(registry.resolve(handle), Some(EvalBufferView { payload: 11, length: 3 }));
    assert_eq!(registry.insert(22, 7), Some(encode_handle(1, 1)));
}

/// Reusing both slots in either order must not resurrect either stale handle.
#[kani::proof]
#[kani::unwind(6)]
fn two_recycled_slots() {
    let mut registry = EvalBufferRegistry::new();
    let a = registry.insert(11, 3).unwrap();
    let b = registry.insert(22, 7).unwrap();
    let (first, last) = if kani::any() { (a, b) } else { (b, a) };
    registry.remove(first).unwrap();
    registry.remove(last).unwrap();
    let c = registry.insert(33, 0).unwrap();
    let d = registry.insert(44, 9).unwrap();
    assert!(registry.free.is_empty());
    assert_eq!(registry.slots.len(), 2);
    assert!(registry.remove(a).is_none() && registry.remove(b).is_none());
    assert_eq!(registry.remove(c), Some(EvalBufferView { payload: 33, length: 0 }));
    assert_eq!(registry.remove(d), Some(EvalBufferView { payload: 44, length: 9 }));
}

/// The production per-slot transition preserves arbitrary payloads on every rejected generation.
/// No registry length, slot position or loop-unwinding assumption is needed for this property.
#[kani::proof]
fn arbitrary_slot_retirement() {
    let generation: u32 = kani::any();
    let candidate: u32 = kani::any();
    let live: bool = kani::any();
    let payload: usize = kani::any();
    let length: usize = kani::any();
    let mut slot = EvalBufferSlot { payload, length, generation, live };
    let result = slot.retire(candidate);
    if live && generation == candidate {
        assert_eq!(result, Some(EvalBufferView { payload, length }));
        assert!(!slot.live && slot.payload == 0 && slot.length == 0);
        assert!(slot.retire(candidate).is_none());
    } else {
        assert!(result.is_none());
        assert_eq!((slot.payload, slot.length, slot.generation, slot.live), (payload, length, generation, live));
    }
}

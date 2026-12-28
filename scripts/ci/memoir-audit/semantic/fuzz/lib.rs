//! Purpose: exercise the production eval registry and foreign owner with LLVM edge feedback.
//! Called from: the isolated libFuzzer launcher.
//! Key details: every input ends with a complete teardown and a stale-handle check.

// Compile the production modules directly, so the isolated lockfile stays
// independent of the compiler release version.
#[path = "../../../../../crates/elephc-memoir/src/eval_buffers.rs"]
pub mod buffers;
#[path = "../../../../../crates/elephc-memoir/src/runtime_foreign_owner.rs"]
pub mod runtime_foreign_owner;
#[path = "../../../../../crates/elephc-memoir/src/runtime_opaque_owner.rs"]
pub mod opaque;
use runtime_foreign_owner::ForeignOpaqueOwner as Owner;
use std::sync::atomic::{AtomicUsize, Ordering};

static DROPS: AtomicUsize = AtomicUsize::new(0);

/// Retire the unique lease issued by publish_new.
unsafe extern "C" fn retire(p: *mut u8) {
    drop(unsafe { opaque::reclaim(p) }.unwrap());
    DROPS.fetch_add(1, Ordering::Relaxed);
}

/// Exercise ownership transitions with an independent model of expected values and counts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn LLVMFuzzerTestOneInput(data: *const u8, len: usize) -> i32 {
    if len == 0 {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    let mut live = Vec::new();
    let mut stale = Vec::new();
    let mut owners: Vec<Owner<u8>> = Vec::new();
    let mut created = 0;
    DROPS.store(0, Ordering::Relaxed);
    for &byte in bytes {
        let index = usize::from(byte >> 3);
        match byte & 7 {
            0 | 1 => {
                let h = buffers::allocate(index).unwrap();
                assert!(!stale.contains(&h));
                live.push((h, index));
            }
            2 if !live.is_empty() => {
                let (h, n) = live[index % live.len()];
                let view = buffers::resolve(h).unwrap();
                assert_eq!(view.length, n);
                assert_ne!(view.payload, 0);
            }
            3 if !live.is_empty() => {
                let (h, _) = live.swap_remove(index % live.len());
                buffers::release(h).unwrap();
                stale.push(h);
            }
            4 if !stale.is_empty() => {
                let h = stale[index % stale.len()];
                assert!(buffers::resolve(h).is_err());
                assert!(buffers::release(h).is_err());
            }
            5 => {
                owners.push(Owner::new(opaque::publish_new(byte), retire).unwrap());
                created += 1;
            }
            6 if !owners.is_empty() => {
                let p = owners.swap_remove(index % owners.len()).into_raw();
                owners.push(Owner::new(p, retire).unwrap());
            }
            7 => {
                owners.pop();
            }
            _ => assert!(buffers::allocate(usize::MAX).is_err()),
        }
        assert_eq!(created, owners.len() + DROPS.load(Ordering::Relaxed));
    }
    drop(owners);
    assert_eq!(created, DROPS.load(Ordering::Relaxed));
    for (h, _) in live {
        buffers::release(h).unwrap();
        assert!(buffers::resolve(h).is_err());
    }
    0
}

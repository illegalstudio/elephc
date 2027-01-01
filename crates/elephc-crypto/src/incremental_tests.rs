//! Purpose:
//! Regression tests proving every hash state is truly incremental: chunked updates
//! equal the one-shot digest and php's digest, `hash_copy` continues independently,
//! and the heap retained by a state does not grow with the input.
//!
//! Called from:
//! - `cargo test -p elephc-crypto` (unit tests of the library).
//!
//! Key details:
//! - Memory is measured with a thread-local counting allocator, so the assertion is on
//!   bytes allocated by the state, not on process RSS or wall-clock time.
//! - Golden values come from `incremental_vectors.rs` (php 8.5).

use crate::algos::{make_with, HashOptions, ALGOS};
use crate::incremental_vectors::{PLAIN, SECRET, SEEDED};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static LIVE: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

/// Global allocator that tracks live and peak bytes per thread.
struct Counting;

unsafe impl GlobalAlloc for Counting {
    /// Allocates through the system allocator and records the live/peak byte counts.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() {
            LIVE.with(|live| {
                live.set(live.get() + layout.size() as isize);
                PEAK.with(|peak| peak.set(peak.get().max(live.get())));
            });
        }
        ptr
    }
    /// Frees through the system allocator and lowers the live byte count.
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.with(|live| live.set(live.get() - layout.size() as isize));
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Lowercase hex of `bytes`.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The 1000-byte php fixture input.
fn long_input() -> Vec<u8> {
    (0..1000).map(|i| ((i * 7 + 3) % 251) as u8).collect()
}

/// The php fixture secret of `n` bytes.
fn secret(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 13 + 5) % 256) as u8).collect()
}

/// Deterministic pseudo-random bytes (xorshift) for cross-checks.
fn noise(len: usize, mut state: u64) -> Vec<u8> {
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// Digest of `data` fed in `chunk`-byte pieces, with an empty update before each piece.
fn chunked(algo: &str, options: &HashOptions, data: &[u8], chunk: usize) -> String {
    let mut state = make_with(algo, options).expect("known algorithm");
    for piece in data.chunks(chunk) {
        state.update(&[]);
        state.update(piece);
    }
    state.update(&[]);
    hex(&state.finalize_box())
}

/// Digest of `data` in one update.
fn one_shot(algo: &str, options: &HashOptions, data: &[u8]) -> String {
    chunked(algo, options, data, data.len().max(1))
}

/// Chunk sizes straddling every block size in use (4, 16, 32, 64, 128, 136, 240, 256).
const CHUNKS: &[usize] = &[1, 3, 7, 15, 16, 17, 31, 33, 63, 64, 65, 127, 128, 129, 241, 255, 1000];

/// Every algorithm matches php for "abc" and the long input, for every chunking.
#[test]
fn every_algorithm_matches_php_for_every_chunking() {
    assert_eq!(PLAIN.len(), ALGOS.len());
    let long = long_input();
    let opts = HashOptions::default();
    for &(algo, abc, long_digest) in PLAIN {
        assert_eq!(one_shot(algo, &opts, b"abc"), abc, "{algo} abc one-shot");
        assert_eq!(one_shot(algo, &opts, &long), long_digest, "{algo} long one-shot");
        for &chunk in CHUNKS {
            assert_eq!(chunked(algo, &opts, b"abc", chunk), abc, "{algo} abc chunk {chunk}");
            assert_eq!(chunked(algo, &opts, &long, chunk), long_digest, "{algo} long chunk {chunk}");
        }
    }
}

/// Seeded murmur3/xxh variants keep php's results, chunked or not.
#[test]
fn seeded_algorithms_match_php_for_every_chunking() {
    let long = long_input();
    let opts = HashOptions { seed: Some(12345), secret: None };
    for &(algo, abc, long_digest) in SEEDED {
        assert_eq!(one_shot(algo, &opts, b"abc"), abc, "{algo} abc");
        for &chunk in CHUNKS {
            assert_eq!(chunked(algo, &opts, &long, chunk), long_digest, "{algo} chunk {chunk}");
        }
    }
}

/// Keyed xxh3/xxh128 keep php's results for the long (streamed) path, chunked or not.
#[test]
fn secret_xxh3_matches_php_for_every_chunking() {
    let long = long_input();
    for &(algo, secret_len, abc, long_digest) in SECRET {
        let opts = HashOptions { seed: None, secret: Some(secret(secret_len)) };
        assert_eq!(one_shot(algo, &opts, b"abc"), abc, "{algo}/{secret_len} abc");
        for &chunk in CHUNKS {
            assert_eq!(
                chunked(algo, &opts, &long, chunk),
                long_digest,
                "{algo}/{secret_len} chunk {chunk}"
            );
        }
    }
}

/// The streaming keyed xxh3 equals the library's one-shot for many lengths, secret
/// sizes and chunkings (covers the short/long switch at 240 and every block boundary).
#[test]
fn secret_xxh3_matches_library_one_shot() {
    for secret_len in [136usize, 137, 192, 200, 255, 256, 300] {
        let key = noise(secret_len, 99 + secret_len as u64);
        let opts = HashOptions { seed: None, secret: Some(key.clone()) };
        let stripes_block = (secret_len - 64) / 8 * 64;
        let mut lengths: Vec<usize> = (0..=300).collect();
        lengths.extend([stripes_block - 1, stripes_block, stripes_block + 1, stripes_block + 64,
            stripes_block * 2, stripes_block * 2 + 1, stripes_block * 3 + 63, 5000]);
        for len in lengths {
            let data = noise(len, 7 + len as u64);
            let want64 = hex(&xxhash_rust::xxh3::xxh3_64_with_secret(&data, &key).to_be_bytes());
            let want128 = hex(&xxhash_rust::xxh3::xxh3_128_with_secret(&data, &key).to_be_bytes());
            for chunk in [1usize, 5, 63, 64, 65, 200, 4096] {
                assert_eq!(chunked("xxh3", &opts, &data, chunk), want64, "xxh3 {secret_len}/{len}/{chunk}");
                assert_eq!(chunked("xxh128", &opts, &data, chunk), want128, "xxh128 {secret_len}/{len}/{chunk}");
            }
        }
    }
}

/// Streaming murmur3 equals the one-shot `murmur3` crate (and php-order words) for
/// every length around each block boundary and several seeds.
#[test]
fn murmur_matches_one_shot_crate() {
    for seed in [0u64, 1, 12345, 0xdead_beef, 0xffff_ffff_ffff_fff0] {
        let opts = HashOptions { seed: Some(seed), secret: None };
        for len in 0..=70usize {
            let data = noise(len, 3 + len as u64);
            let a = murmur3::murmur3_32(&mut &data[..], seed as u32).unwrap().to_be_bytes();
            let c = murmur3::murmur3_x86_128(&mut &data[..], seed as u32).unwrap();
            let mut c_bytes = Vec::new();
            for word in 0..4 {
                c_bytes.extend(((c >> (32 * word)) as u32).to_be_bytes());
            }
            for chunk in [1usize, 3, 4, 5, 16, 17, 100] {
                assert_eq!(chunked("murmur3a", &opts, &data, chunk), hex(&a), "a {seed}/{len}/{chunk}");
                assert_eq!(chunked("murmur3c", &opts, &data, chunk), hex(&c_bytes), "c {seed}/{len}/{chunk}");
            }
            assert_eq!(
                chunked("murmur3f", &opts, &data, 1),
                chunked("murmur3f", &opts, &data, 1000),
                "f {seed}/{len}"
            );
        }
    }
}

/// Chunked equals one-shot for random lengths on every algorithm (no php needed).
#[test]
fn chunked_equals_one_shot_for_random_inputs() {
    let opts = HashOptions::default();
    for &algo in ALGOS {
        for len in [0usize, 1, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257, 1023, 4097] {
            let data = noise(len, 11 + len as u64);
            let want = one_shot(algo, &opts, &data);
            for chunk in [1usize, 9, 32, 64, 100, 129] {
                assert_eq!(chunked(algo, &opts, &data, chunk), want, "{algo} {len}/{chunk}");
            }
        }
    }
}

/// A copied context continues independently of the original, for every algorithm.
#[test]
fn copied_context_continues_independently() {
    let data = noise(900, 5);
    let (head, tail) = data.split_at(333);
    let other = noise(77, 6);
    for &algo in ALGOS {
        for (opts, name) in [
            (HashOptions::default(), "plain"),
            (HashOptions { seed: Some(9), secret: None }, "seeded"),
            (HashOptions { seed: None, secret: Some(secret(200)) }, "secret"),
        ] {
            let Some(mut state) = make_with(algo, &opts) else { continue };
            state.update(head);
            let mut copy = state.box_clone();
            state.update(tail);
            copy.update(&other);
            let original = hex(&state.finalize_box());
            let copied = hex(&copy.finalize_box());
            let mut expect_original = make_with(algo, &opts).unwrap();
            expect_original.update(&data);
            let mut expect_copy = make_with(algo, &opts).unwrap();
            expect_copy.update(head);
            expect_copy.update(&other);
            assert_eq!(original, hex(&expect_original.finalize_box()), "{algo}/{name} original");
            assert_eq!(copied, hex(&expect_copy.finalize_box()), "{algo}/{name} copy");
        }
    }
}

/// Heap allocated by a state while hashing 8 MiB stays bounded, for every algorithm.
#[test]
fn state_memory_does_not_grow_with_input() {
    const CHUNK: usize = 64 * 1024;
    const ROUNDS: usize = 128; // 8 MiB
    const BOUND: isize = 32 * 1024;
    let block = noise(CHUNK, 42);
    let configs = [
        HashOptions::default(),
        HashOptions { seed: Some(7), secret: None },
        HashOptions { seed: None, secret: Some(secret(200)) },
    ];
    for &algo in ALGOS {
        for opts in &configs {
            let Some(mut state) = make_with(algo, opts) else { continue };
            // The state's own footprint (and any buffer it grows) counts from here.
            let base = LIVE.with(|live| live.get());
            PEAK.with(|peak| peak.set(base));
            for _ in 0..ROUNDS {
                state.update(&block);
            }
            let mut copy = state.box_clone();
            copy.update(&block);
            let digest = state.finalize_box();
            drop(copy.finalize_box());
            let peak = PEAK.with(|peak| peak.get()) - base;
            assert!(peak < BOUND, "{algo} {opts:?}: peaked at {peak} bytes over {} fed", CHUNK * ROUNDS);
            assert!(!digest.is_empty());
        }
    }
}

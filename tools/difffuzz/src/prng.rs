//! Purpose:
//! Small deterministic pseudo-random generator (splitmix64) used by every generator.
//!
//! Called from:
//! - `main.rs` (per-case seeding) and every module under `gen/`.
//!
//! Key details:
//! - No external crates: the same `(seed, case)` pair always yields the same stream, on every platform.
//! - `for_case` mixes the global seed and the case index so a single case can be regenerated alone.

/// Deterministic splitmix64 generator.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Creates a generator from a raw seed.
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    /// Creates the generator for case `case` of run `seed`, independent of every other case.
    pub fn for_case(seed: u64, case: u64) -> Rng {
        let mut r = Rng::new(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17));
        // Burn a few outputs so nearby seeds diverge immediately.
        for _ in 0..4 {
            r.next_u64();
        }
        r
    }

    /// Returns the next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a value in `0..n` (`n` must be non-zero).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// Returns a value in `lo..=hi`.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next_u64() % ((hi - lo) as u64 + 1)) as i64
    }

    /// Returns true with probability `num / den`.
    pub fn chance(&mut self, num: usize, den: usize) -> bool {
        self.below(den) < num
    }

    /// Picks one element of a non-empty slice.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same seed must always produce the same stream.
    #[test]
    fn same_seed_same_stream() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    /// Different cases of one seed must diverge, and one case must be reproducible.
    #[test]
    fn cases_are_independent_and_reproducible() {
        let x = Rng::for_case(7, 1).next_u64();
        let y = Rng::for_case(7, 2).next_u64();
        assert_ne!(x, y);
        assert_eq!(x, Rng::for_case(7, 1).next_u64());
    }

    /// Bounded helpers must stay inside their ranges.
    #[test]
    fn bounds_hold() {
        let mut r = Rng::new(1);
        for _ in 0..1000 {
            assert!(r.below(5) < 5);
            let v = r.range(-3, 3);
            assert!((-3..=3).contains(&v));
        }
    }
}

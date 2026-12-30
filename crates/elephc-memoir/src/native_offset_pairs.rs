//! Purpose:
//! Owns the signed word-pair layout shared by native regex match buffers.
//!
//! Called from:
//! - Memoir's codegen offset-pair emitters and Magician's PCRE provider adapter.
//!
//! Key details:
//! - Each pair stores a start and end. The first pair can supply the input search range.
//! - Unmatched groups have negative offsets.

const WORDS: usize = 2;
#[cfg(feature = "codegen")]
pub(crate) const PAIR_BYTES: usize = core::mem::size_of::<[i64; WORDS]>();
#[cfg(feature = "codegen")]
pub(crate) const END_BYTES: usize = core::mem::size_of::<i64>();

/// Owned temporary buffer of contiguous pairs for the native regex provider.
#[cfg(feature = "runtime")]
pub struct NativeOffsetPairs(Vec<i64>);

#[cfg(feature = "runtime")]
impl NativeOffsetPairs {
    /// Allocates space for a full match and its captures, publishing the initial search range.
    #[inline]
    pub fn with_search_range(count: usize, start: usize, end: usize) -> Option<Self> {
        let start = i64::try_from(start).ok()?;
        let end = i64::try_from(end).ok()?;
        let length = count.checked_mul(WORDS)?;
        if length == 0 || length > isize::MAX as usize / core::mem::size_of::<i64>() {
            return None;
        }
        let mut words = vec![-1; length];
        words[..WORDS].copy_from_slice(&[start, end]);
        Some(Self(words))
    }

    /// Returns the number of pairs the native provider can write.
    #[inline]
    pub fn pair_count(&self) -> u64 {
        (self.0.len() / WORDS) as u64
    }

    /// Returns the address of the pair buffer for the duration of a native call.
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut i64 {
        self.0.as_mut_ptr()
    }

    /// Reads each result pair, representing negative offsets as an unmatched capture.
    #[inline]
    pub fn ranges(&self) -> impl ExactSizeIterator<Item = Option<(usize, usize)>> + '_ {
        self.0.chunks_exact(WORDS).map(|pair| {
            Some((usize::try_from(pair[0]).ok()?, usize::try_from(pair[1]).ok()?))
        })
    }
}

#[cfg(all(test, feature = "runtime"))]
mod tests {
    use super::*;

    /// The provider's first two words carry the range and untouched groups stay unmatched.
    #[test]
    fn native_offset_pairs_publish_input_and_decode_unmatched_groups() {
        let pairs = NativeOffsetPairs::with_search_range(2, 3, 10).unwrap();
        assert_eq!(pairs.pair_count(), 2);
        assert_eq!(pairs.ranges().collect::<Vec<_>>(), [Some((3, 10)), None]);
        assert!(NativeOffsetPairs::with_search_range(0, 0, 0).is_none());
        assert!(NativeOffsetPairs::with_search_range(usize::MAX, 0, 0).is_none());
    }
}

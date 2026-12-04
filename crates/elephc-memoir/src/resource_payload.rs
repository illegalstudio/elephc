//! Purpose:
//! Defines the shared native payload namespace for eval-managed resources.
//!
//! Called from:
//! - Native resource inventory and Magician resource creation.
//!
//! Key details:
//! - Independent eval activations coexist in the same native resource inventory.
//! - PHP display ids are assigned separately by the native request.

/// First eval payload, above file descriptors, synthetic handles and user-space addresses.
pub const EVAL_RESOURCE_PAYLOAD_BASE: i64 = 1 << 62;

/// Reserved payload of PHP's ambient stream context, whose display id is 4.
pub const EVAL_DEFAULT_CONTEXT_PAYLOAD: i64 = EVAL_RESOURCE_PAYLOAD_BASE - 1;

#[cfg(feature = "runtime")]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(feature = "runtime")]
static NEXT_EVAL_PAYLOAD: AtomicU64 = AtomicU64::new(EVAL_RESOURCE_PAYLOAD_BASE as u64);

/// Reserves a positive native payload that no other eval activation can hand out.
#[cfg(feature = "runtime")]
pub fn reserve_eval_resource_payload() -> i64 {
    let payload = NEXT_EVAL_PAYLOAD.fetch_add(1, Ordering::Relaxed);
    i64::try_from(payload).expect("exhausted eval resource payloads")
}

#[cfg(all(test, feature = "runtime"))]
mod tests {
    use super::*;

    /// Allocations stay ordered and clear the native namespace and its reserved default.
    #[test]
    fn eval_payloads_stay_in_the_positive_eval_namespace() {
        let first = reserve_eval_resource_payload();
        let second = reserve_eval_resource_payload();
        assert!(EVAL_DEFAULT_CONTEXT_PAYLOAD > 1_i64 << 56);
        assert!(first >= EVAL_RESOURCE_PAYLOAD_BASE);
        assert!(second > first);
    }
}

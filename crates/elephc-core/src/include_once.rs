//! The `include_once` label derivation shared by the resolver and the preludes.

use std::path::Path;

/// Returns the dedup label for an `include_once` path (FNV-1a over the path bytes).
pub fn include_once_label(path: &Path) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("_include_once_{hash:016x}")
}

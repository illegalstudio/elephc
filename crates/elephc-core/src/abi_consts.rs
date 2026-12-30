//! ABI boundary constants shared by the root crate and the `elephc-abi` emit cluster.
//! Extracted from the root crate (split step 16) so `elephc-abi` does not depend on
//! `codegen_support::{cdylib, try_handlers}`.

/// cdylib boundary status: the runtime call failed.
pub const STATUS_RUNTIME_FAILURE: i32 = 4;

/// cdylib boundary symbol holding the active flag.
pub const BOUNDARY_ACTIVE: &str = "_elephc_boundary_active";

/// cdylib boundary symbol holding the status word.
pub const BOUNDARY_STATUS: &str = "_elephc_boundary_status";

/// Offset of the transferred heap owner after the cleanup activation prefix.
pub const EXCEPTION_GUARD_OWNER_OFFSET: usize = 24;

/// The largest value `zend_set_timeout_ex()` arms; anything above it arms nothing.
pub const MAX_TIMEOUT_SECONDS: i64 = 999_999_999;

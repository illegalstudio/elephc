//! Synthetic method bodies and lookup tables for the calendar/datetime builtin types.
//!
//! Moved from the root crate's `types::checker::builtin_types` (split step 52) so the
//! bodies live next to `synthetic_class`, which they build.

pub mod calendar_bodies;
pub mod datetime_bodies;
pub mod timezone_ids;

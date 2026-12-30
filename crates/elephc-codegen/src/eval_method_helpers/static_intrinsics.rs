//! Purpose:
//! Verifies that eval dispatch can reach reviewed native static intrinsic wrappers.
//!
//! Called from:
//! - Eval method helper unit tests on every supported target.
//!
//! Key details:
//! - Fiber suspension retains the ordinary method signature and private result-owner marker.
//! - The runtime wrapper clones the consumed value and omits the hidden called-class word.

use super::*;
use crate::platform::Target;

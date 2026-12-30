//! Purpose:
//! Lowers `__elephc_curl_easy_errno($handle)` — report the `CURLcode` from the handle's
//! most recent transfer.
//!
//! Called from:
//! - `crate::lower_inst::runtime_functions::group_13`.
//!
//! Key details:
//! - The runtime helper SIGN-extends this one's `int32_t`, unlike its boolean siblings,
//!   because a `CURLcode` is a signed enum value rather than a flag.

use crate::abi;
use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::Instruction;

use super::super::store_if_result;
use super::shared::{ensure_curl_arg_count, load_handle_to_first_arg};

/// Lowers `__elephc_curl_easy_errno($handle)` through the error-code helper.
pub fn lower_curl_easy_errno(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_curl_arg_count(inst, "__elephc_curl_easy_errno", 1)?;
    load_handle_to_first_arg(ctx, inst, 0, "curl_errno")?;
    crate::curl::publish_elephc_curl_function_pointers(ctx.emitter);
    abi::emit_call_label(ctx.emitter, "__rt_curl_easy_errno");
    store_if_result(ctx, inst)
}

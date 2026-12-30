//! Purpose:
//! Lowers `__elephc_curl_easy_perform($handle)` — run the handle's configured transfer to
//! completion and report whether libcurl accepted it.
//!
//! Called from:
//! - `crate::lower_inst::runtime_functions::group_13`.
//!
//! Key details:
//! - The only operand is the boxed handle, unboxed into the first C argument register.
//! - The answer is a plain `0`/`1`; the specific failure reason is read afterwards
//!   through `curl_errno()` / `curl_error()`, exactly as in PHP.

use crate::abi;
use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::Instruction;

use super::super::store_if_result;
use super::shared::{ensure_curl_arg_count, load_handle_to_first_arg};

/// Lowers `__elephc_curl_easy_perform($handle)` through the transfer helper.
pub fn lower_curl_easy_perform(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_curl_arg_count(inst, "__elephc_curl_easy_perform", 1)?;
    // BEFORE the handle is loaded: publishing clobbers the argument registers, and the
    // default write path needs the sink in place for the duration of the transfer.
    crate::curl::publish_elephc_curl_output_sink(ctx.emitter);
    load_handle_to_first_arg(ctx, inst, 0, "curl_exec")?;
    crate::curl::publish_elephc_curl_function_pointers(ctx.emitter);
    abi::emit_call_label(ctx.emitter, "__rt_curl_easy_perform");
    store_if_result(ctx, inst)
}

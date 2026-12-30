//! Purpose:
//! Dispatches the iconv and `ext/curl` group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - This group owns the iconv and curl extension families.

use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::{Instruction, RuntimeFnId};

/// Lowers a target owned by bounded dispatch group 14, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::Iconv => Some({
            crate::lower_inst::builtins::iconv::lower_iconv(ctx, inst)
        }),
        RuntimeFnId::IconvGetEncoding => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_get_encoding(ctx, inst)
        }),
        RuntimeFnId::IconvMimeDecode => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_mime_decode(ctx, inst)
        }),
        RuntimeFnId::IconvMimeDecodeHeaders => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_mime_decode_headers(ctx, inst)
        }),
        RuntimeFnId::IconvMimeEncode => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_mime_encode(ctx, inst)
        }),
        RuntimeFnId::IconvSetEncoding => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_set_encoding(ctx, inst)
        }),
        RuntimeFnId::IconvStrlen => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_strlen(ctx, inst)
        }),
        RuntimeFnId::IconvStrpos => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_strpos(ctx, inst)
        }),
        RuntimeFnId::IconvStrrpos => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_strrpos(ctx, inst)
        }),
        RuntimeFnId::IconvSubstr => Some({
            crate::lower_inst::builtins::iconv::lower_iconv_substr(ctx, inst)
        }),
        RuntimeFnId::CurlEasyBody => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_body(ctx, inst)
        }),
        RuntimeFnId::CurlEasyErrno => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_errno(ctx, inst)
        }),
        RuntimeFnId::CurlEasyError => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_error(ctx, inst)
        }),
        RuntimeFnId::CurlEasyGetinfoLong => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_getinfo_long(ctx, inst)
        }),
        RuntimeFnId::CurlEasyGetinfoDouble => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_getinfo_double(ctx, inst)
        }),
        RuntimeFnId::CurlEasyStrOp => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_str_op(ctx, inst)
        }),
        RuntimeFnId::CurlEasyCopy => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_copy(ctx, inst)
        }),
        RuntimeFnId::CurlEasyPause => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_pause(ctx, inst)
        }),
        RuntimeFnId::CurlEasyReset => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_reset(ctx, inst)
        }),
        RuntimeFnId::CurlEasyUpkeep => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_upkeep(ctx, inst)
        }),
        RuntimeFnId::CurlStrerror => Some({
            crate::lower_inst::builtins::curl::lower_curl_strerror(ctx, inst)
        }),
        RuntimeFnId::CurlEasyInit => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_init(ctx, inst)
        }),
        RuntimeFnId::CurlEasyFromId => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_from_id(ctx, inst)
        }),
        RuntimeFnId::CurlEasyPerform => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_perform(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetCallback => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_set_callback(ctx, inst)
        }),
        RuntimeFnId::CurlAdapterAddr => Some({
            crate::lower_inst::builtins::curl::lower_curl_adapter_addr(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetoptLong => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_setopt_long(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetoptStr => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_setopt_str(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetoptNull => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_setopt_null(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetoptSlist => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_setopt_slist(ctx, inst)
        }),
        RuntimeFnId::CurlOptionKind => Some({
            crate::lower_inst::builtins::curl::lower_curl_option_kind(ctx, inst)
        }),
        RuntimeFnId::CurlSetoptUnsupportedWarning => Some({
            crate::lower_inst::builtins::curl::lower_curl_setopt_unsupported_warning(
                ctx, inst,
            )
        }),
        RuntimeFnId::CurlVersion => Some({
            crate::lower_inst::builtins::curl::lower_curl_version(ctx, inst)
        }),
        RuntimeFnId::CurlEasyId => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_id(ctx, inst)
        }),
        RuntimeFnId::CurlMultiInit => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_init(ctx, inst)
        }),
        RuntimeFnId::CurlMultiAdd => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_add(ctx, inst)
        }),
        RuntimeFnId::CurlMultiRemove => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_remove(ctx, inst)
        }),
        RuntimeFnId::CurlMultiExec => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_exec(ctx, inst)
        }),
        RuntimeFnId::CurlMultiSelect => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_select(ctx, inst)
        }),
        RuntimeFnId::CurlMultiInfoRead => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_info_read(ctx, inst)
        }),
        RuntimeFnId::CurlMultiSetopt => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_setopt(ctx, inst)
        }),
        RuntimeFnId::CurlMultiErrno => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_errno(ctx, inst)
        }),
        RuntimeFnId::CurlMultiStrerror => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_strerror(ctx, inst)
        }),
        RuntimeFnId::CurlMultiSetoptUnsupportedWarning => Some({
            crate::lower_inst::builtins::curl::lower_curl_multi_setopt_unsupported_warning(
                ctx, inst,
            )
        }),
        RuntimeFnId::CurlShareInit => Some({
            crate::lower_inst::builtins::curl::lower_curl_share_init(ctx, inst)
        }),
        RuntimeFnId::CurlShareSetopt => Some({
            crate::lower_inst::builtins::curl::lower_curl_share_setopt(ctx, inst)
        }),
        RuntimeFnId::CurlShareErrno => Some({
            crate::lower_inst::builtins::curl::lower_curl_share_errno(ctx, inst)
        }),
        RuntimeFnId::CurlShareStrerror => Some({
            crate::lower_inst::builtins::curl::lower_curl_share_strerror(ctx, inst)
        }),
        RuntimeFnId::CurlEasySetShare => Some({
            crate::lower_inst::builtins::curl::lower_curl_easy_set_share(ctx, inst)
        }),
        RuntimeFnId::CurlShareInitPersistent => Some({
            crate::lower_inst::builtins::curl::lower_curl_share_init_persistent(
                ctx, inst,
            )
        }),
        RuntimeFnId::CurlMimeNew => Some({
            crate::lower_inst::builtins::curl::lower_curl_mime_new(ctx, inst)
        }),
        RuntimeFnId::CurlMimeAddPart => Some({
            crate::lower_inst::builtins::curl::lower_curl_mime_add_part(ctx, inst)
        }),
        RuntimeFnId::CurlMimePartField => Some({
            crate::lower_inst::builtins::curl::lower_curl_mime_part_field(ctx, inst)
        }),
        RuntimeFnId::CurlMimePost => Some({
            crate::lower_inst::builtins::curl::lower_curl_mime_post(ctx, inst)
        }),
        RuntimeFnId::CurlMimeAbort => Some({
            crate::lower_inst::builtins::curl::lower_curl_mime_abort(ctx, inst)
        }),
        _ => None,
    }
}

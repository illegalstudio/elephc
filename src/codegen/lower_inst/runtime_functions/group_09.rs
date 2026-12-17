//! Purpose:
//! Dispatches one bounded group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - Extracted bodies remain thin calls into target-aware backend emitters.

use crate::codegen::context::FunctionContext;
use crate::codegen::Result;
use crate::ir::{RuntimeFnId, Instruction};

/// Lowers a target owned by bounded dispatch group 09, or returns `None`.
pub(super) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::SplAutoloadUnregister => Some({
            crate::codegen::lower_inst::builtins::spl::lower_spl_autoload_bool(
                    ctx,
                    inst,
                    "spl_autoload_unregister",
                )
        }),
        RuntimeFnId::SplClasses => Some({
            crate::codegen::lower_inst::builtins::spl::lower_spl_classes(ctx, inst)
        }),
        RuntimeFnId::SplObjectHash => Some({
            crate::codegen::lower_inst::builtins::spl::lower_spl_object_hash(ctx, inst)
        }),
        RuntimeFnId::SplObjectId => Some({
            crate::codegen::lower_inst::builtins::spl::lower_spl_object_id(ctx, inst)
        }),
        RuntimeFnId::Base64Decode => Some({
            crate::codegen::lower_inst::builtins::strings::lower_base64_decode(ctx, inst)
        }),
        RuntimeFnId::Base64DecodedLen => Some({
            crate::codegen::lower_inst::builtins::strings::lower_base64_decoded_len(ctx, inst)
        }),
        RuntimeFnId::Chop => Some({
            crate::codegen::lower_inst::builtins::strings::lower_trim_like(
                    ctx,
                    inst,
                    "chop",
                    "__rt_rtrim",
                    "__rt_rtrim_mask",
                )
        }),
        RuntimeFnId::Chr => Some({
            crate::codegen::lower_inst::builtins::strings::lower_chr(ctx, inst)
        }),
        RuntimeFnId::Crc32 => Some({
            crate::codegen::lower_inst::builtins::strings::lower_crc32(ctx, inst)
        }),
        RuntimeFnId::CtypeAlnum => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_alnum(ctx, inst)
        }),
        RuntimeFnId::CtypeAlpha => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_alpha(ctx, inst)
        }),
        RuntimeFnId::CtypeCntrl => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_cntrl(ctx, inst)
        }),
        RuntimeFnId::CtypeDigit => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_digit(ctx, inst)
        }),
        RuntimeFnId::CtypeGraph => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_graph(ctx, inst)
        }),
        RuntimeFnId::CtypeLower => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_lower(ctx, inst)
        }),
        RuntimeFnId::CtypePrint => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_print(ctx, inst)
        }),
        RuntimeFnId::CtypePunct => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_punct(ctx, inst)
        }),
        RuntimeFnId::CtypeSpace => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_space(ctx, inst)
        }),
        RuntimeFnId::CtypeUpper => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_upper(ctx, inst)
        }),
        RuntimeFnId::CtypeXdigit => Some({
            crate::codegen::lower_inst::builtins::ctype::lower_ctype_xdigit(ctx, inst)
        }),
        RuntimeFnId::ElephcNlLanginfo => Some({
            crate::codegen::lower_inst::builtins::setlocale::lower_nl_langinfo(ctx, inst)
        }),
        RuntimeFnId::ElephcSetlocaleQuery => Some({
            crate::codegen::lower_inst::builtins::setlocale::lower_setlocale_query(ctx, inst)
        }),
        RuntimeFnId::ElephcSetlocaleSet => Some({
            crate::codegen::lower_inst::builtins::setlocale::lower_setlocale_set(ctx, inst)
        }),
        RuntimeFnId::Explode => Some({
            crate::codegen::lower_inst::builtins::strings::lower_explode(ctx, inst)
        }),
        RuntimeFnId::GraphemeStrrev => Some({
            crate::codegen::lower_inst::builtins::strings::lower_grapheme_strrev(ctx, inst)
        }),
        RuntimeFnId::Gzcompress => Some({
            crate::codegen::lower_inst::builtins::strings::lower_gzcompress(ctx, inst)
        }),
        RuntimeFnId::Gzdeflate => Some({
            crate::codegen::lower_inst::builtins::strings::lower_gzdeflate(ctx, inst)
        }),
        RuntimeFnId::Gzinflate => Some({
            crate::codegen::lower_inst::builtins::strings::lower_gzinflate(ctx, inst)
        }),
        RuntimeFnId::Gzuncompress => Some({
            crate::codegen::lower_inst::builtins::strings::lower_gzuncompress(ctx, inst)
        }),
        RuntimeFnId::Hash => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash(ctx, inst)
        }),
        RuntimeFnId::HashAlgos => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_algos(ctx, inst)
        }),
        RuntimeFnId::HashCopy => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_copy(ctx, inst)
        }),
        RuntimeFnId::HashEquals => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_equals(ctx, inst)
        }),
        RuntimeFnId::HashFinal => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_final(ctx, inst)
        }),
        RuntimeFnId::HashHmac => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_hmac(ctx, inst)
        }),
        RuntimeFnId::HashInit => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_init(ctx, inst)
        }),
        RuntimeFnId::HashUpdate => Some({
            crate::codegen::lower_inst::builtins::strings::lower_hash_update(ctx, inst)
        }),
        RuntimeFnId::SodiumBox => Some({
            crate::codegen::lower_inst::builtins::strings::lower_sodium_box(ctx, inst)
        }),
        RuntimeFnId::SodiumStatus => Some({
            crate::codegen::lower_inst::builtins::strings::lower_sodium_status(ctx, inst)
        }),
        RuntimeFnId::OpensslCipherIvLength => Some({
            crate::codegen::lower_inst::builtins::openssl::lower_openssl_cipher_iv_length(ctx, inst)
        }),
        RuntimeFnId::OpensslDecrypt => Some({
            crate::codegen::lower_inst::builtins::openssl::lower_openssl_decrypt(ctx, inst)
        }),
        RuntimeFnId::OpensslEncrypt => Some({
            crate::codegen::lower_inst::builtins::openssl::lower_openssl_encrypt(ctx, inst)
        }),
        RuntimeFnId::OpensslGetCipherMethods => Some({
            crate::codegen::lower_inst::builtins::openssl::lower_openssl_get_cipher_methods(ctx, inst)
        }),
        RuntimeFnId::HtmlEntityDecode => Some({
            crate::codegen::lower_inst::builtins::strings::lower_html_entity_decode(ctx, inst)
        }),
        RuntimeFnId::HighlightFile => Some({
            crate::codegen::lower_inst::builtins::eval::lower_eval_highlight(ctx, inst, "highlight_file")
        }),
        RuntimeFnId::HighlightString => Some({
            crate::codegen::lower_inst::builtins::eval::lower_eval_highlight(ctx, inst, "highlight_string")
        }),
        RuntimeFnId::Htmlentities => Some({
            crate::codegen::lower_inst::builtins::strings::lower_html_escape(ctx, inst, "htmlentities")
        }),
        RuntimeFnId::Htmlspecialchars => Some({
            crate::codegen::lower_inst::builtins::strings::lower_html_escape(ctx, inst, "htmlspecialchars")
        }),
        RuntimeFnId::Implode | RuntimeFnId::Join => Some({
            crate::codegen::lower_inst::builtins::strings::lower_implode(ctx, inst, target.as_eir())
        }),
        RuntimeFnId::InetNtop => Some({
            crate::codegen::lower_inst::builtins::strings::lower_inet(
                    ctx,
                    inst,
                    "inet_ntop",
                    "__rt_inet_ntop",
                )
        }),
        RuntimeFnId::InetPton => Some({
            crate::codegen::lower_inst::builtins::strings::lower_inet(
                    ctx,
                    inst,
                    "inet_pton",
                    "__rt_inet_pton",
                )
        }),
        RuntimeFnId::InetPtonLen => Some({
            crate::codegen::lower_inst::builtins::strings::lower_inet_pton_len(ctx, inst)
        }),
        RuntimeFnId::Ip2long => Some({
            crate::codegen::lower_inst::builtins::strings::lower_ip2long(ctx, inst)
        }),
        RuntimeFnId::Ip2longInt => Some({
            crate::codegen::lower_inst::builtins::strings::lower_ip2long_int(ctx, inst)
        }),
        RuntimeFnId::Lcfirst => Some({
            crate::codegen::lower_inst::builtins::strings::lower_lcfirst(ctx, inst)
        }),
        RuntimeFnId::Long2ip => Some({
            crate::codegen::lower_inst::builtins::strings::lower_long2ip(ctx, inst)
        }),
        RuntimeFnId::Ltrim => Some({
            crate::codegen::lower_inst::builtins::strings::lower_trim_like(
                    ctx,
                    inst,
                    "ltrim",
                    "__rt_ltrim",
                    "__rt_ltrim_mask",
                )
        }),
        _ => None,
    }
}

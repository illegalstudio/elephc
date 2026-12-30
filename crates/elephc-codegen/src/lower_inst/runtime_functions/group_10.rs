//! Purpose:
//! Dispatches one bounded group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - Extracted bodies remain thin calls into target-aware backend emitters.

use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::{RuntimeFnId, Instruction};

/// Lowers a target owned by bounded dispatch group 10, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::MbStrposInt
        | RuntimeFnId::MbStriposInt
        | RuntimeFnId::MbStrrposInt
        | RuntimeFnId::MbStrriposInt => Some({
            crate::lower_inst::builtins::strings::lower_mb_position_int(ctx, inst, target)
        }),
        RuntimeFnId::MbStrstrLen
        | RuntimeFnId::MbStristrLen
        | RuntimeFnId::MbStrrchrLen
        | RuntimeFnId::MbStrrichrLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_strstr_len(ctx, inst, target)
        }),
        RuntimeFnId::MbEncodingAliasesCount => Some({
            crate::lower_inst::builtins::strings::lower_mb_encoding_aliases_count(ctx, inst, target)
        }),
        RuntimeFnId::MbInternalEncodingInt
        | RuntimeFnId::MbLanguageInt
        | RuntimeFnId::MbHttpOutputInt
        | RuntimeFnId::MbRegexEncodingInt
        | RuntimeFnId::MbSubstituteCharacterInt => Some({
            crate::lower_inst::builtins::strings::lower_mb_setting_int(ctx, inst, target)
        }),
        RuntimeFnId::MbHttpInputLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_http_input_len(ctx, inst, target)
        }),
        RuntimeFnId::MbRegexSetOptionsLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_regex_set_options_len(ctx, inst, target)
        }),
        RuntimeFnId::MbGetInfoLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_get_info_len(ctx, inst, target)
        }),
        RuntimeFnId::MbListEncodingsCount => Some({
            crate::lower_inst::builtins::strings::lower_mb_list_encodings_count(ctx, inst, target)
        }),
        RuntimeFnId::MbPreferredMimeNameLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_preferred_mime_name_len(ctx, inst, target)
        }),
        RuntimeFnId::MbSplitCount => Some({
            crate::lower_inst::builtins::strings::lower_mb_split_count(ctx, inst, target)
        }),
        RuntimeFnId::MbEregReplaceLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_ereg_replace_len(ctx, inst, target)
        }),
        RuntimeFnId::MbEncodeNumericentityLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_encode_numericentity_len(ctx, inst, target)
        }),
        RuntimeFnId::MbDecodeNumericentityLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_decode_numericentity_len(ctx, inst, target)
        }),
        RuntimeFnId::MbConvertEncodingLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_convert_encoding_len(ctx, inst, target)
        }),
        RuntimeFnId::MbStrSplitCount => Some({
            crate::lower_inst::builtins::strings::lower_mb_str_split_count(ctx, inst, target)
        }),
        RuntimeFnId::MbOrdInt => Some({
            crate::lower_inst::builtins::strings::lower_mb_ord_int(ctx, inst, target)
        }),
        RuntimeFnId::MbDetectOrderSingle => Some({
            crate::lower_inst::builtins::strings::lower_mb_detect_order_single(ctx, inst, target)
        }),
        RuntimeFnId::MbDetectEncodingLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_detect_encoding_len(ctx, inst, target)
        }),
        RuntimeFnId::MbChrLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_chr_len(ctx, inst, target)
        }),
        RuntimeFnId::MbStrimwidthLen => Some({
            crate::lower_inst::builtins::strings::lower_mb_strimwidth_len(ctx, inst, target)
        }),
        RuntimeFnId::MbStrlen => Some({
            crate::lower_inst::builtins::strings::lower_mb_strlen(
                ctx, inst, target.mbstring_operation().expect("mbstring runtime operation"),
            )
        }),
        RuntimeFnId::MbStrwidth
        | RuntimeFnId::MbStrtoupper
        | RuntimeFnId::MbStrtolower
        | RuntimeFnId::MbConvertCase
        | RuntimeFnId::MbUcfirst
        | RuntimeFnId::MbLcfirst
        | RuntimeFnId::MbStrimwidth
        | RuntimeFnId::MbSubstr
        | RuntimeFnId::MbStrcut
        | RuntimeFnId::MbScrub
        | RuntimeFnId::MbTrim
        | RuntimeFnId::MbLtrim
        | RuntimeFnId::MbRtrim
        | RuntimeFnId::MbStrPad
        | RuntimeFnId::MbConvertKana
        | RuntimeFnId::MbSubstrCount
        | RuntimeFnId::MbOrd
        | RuntimeFnId::MbChr
        | RuntimeFnId::MbStrpos
        | RuntimeFnId::MbStripos
        | RuntimeFnId::MbStrrpos
        | RuntimeFnId::MbStrripos
        | RuntimeFnId::MbStrstr
        | RuntimeFnId::MbStristr
        | RuntimeFnId::MbStrrchr
        | RuntimeFnId::MbStrrichr
        | RuntimeFnId::MbLanguage
        | RuntimeFnId::MbInternalEncoding
        | RuntimeFnId::MbHttpOutput
        | RuntimeFnId::MbEncodingAliases
        | RuntimeFnId::MbStrSplit
        | RuntimeFnId::MbSubstituteCharacter
        | RuntimeFnId::MbListEncodings
        | RuntimeFnId::MbDetectOrder
        | RuntimeFnId::MbDetectEncoding
        | RuntimeFnId::MbConvertEncoding
        | RuntimeFnId::MbConvertVariables
        | RuntimeFnId::MbEncodeNumericentity
        | RuntimeFnId::MbDecodeMimeheader
        | RuntimeFnId::MbEncodeMimeheader
        | RuntimeFnId::MbOutputHandler
        | RuntimeFnId::MbGetInfo
        | RuntimeFnId::SharedIni
        | RuntimeFnId::MbParseStr
        | RuntimeFnId::ParseStr
        | RuntimeFnId::MbSendMail
        | RuntimeFnId::MbHttpInput
        | RuntimeFnId::MbRegexEncoding
        | RuntimeFnId::MbRegexSetOptions
        | RuntimeFnId::MbEregMatch
        | RuntimeFnId::MbEreg
        | RuntimeFnId::MbEregi
        | RuntimeFnId::MbEregSearchInit
        | RuntimeFnId::MbEregSearch
        | RuntimeFnId::MbEregSearchPos
        | RuntimeFnId::MbEregSearchRegs
        | RuntimeFnId::MbEregSearchGetpos
        | RuntimeFnId::MbEregSearchGetregs
        | RuntimeFnId::MbEregSearchSetpos
        | RuntimeFnId::MbSplit
        | RuntimeFnId::MbEregReplace
        | RuntimeFnId::MbEregReplaceCallback
        | RuntimeFnId::MbEregiReplace
        | RuntimeFnId::MbDecodeNumericentity
        | RuntimeFnId::MbCheckEncoding
        | RuntimeFnId::MbPreferredMimeName => Some({
            crate::lower_inst::builtins::strings::lower_mbstring(
                ctx, inst, target.mbstring_operation().expect("mbstring runtime operation"),
            )
        }),
        RuntimeFnId::Md5 => Some({
            crate::lower_inst::builtins::strings::lower_md5(ctx, inst)
        }),
        RuntimeFnId::NumberFormat => Some({
            crate::lower_inst::builtins::strings::lower_number_format(ctx, inst)
        }),
        RuntimeFnId::Ord => Some({
            crate::lower_inst::builtins::strings::lower_ord(ctx, inst)
        }),
        RuntimeFnId::Printf => Some({
            crate::lower_inst::builtins::strings::lower_printf(ctx, inst)
        }),
        RuntimeFnId::Rtrim => Some({
            crate::lower_inst::builtins::strings::lower_trim_like(
                    ctx,
                    inst,
                    "rtrim",
                    "__rt_rtrim",
                    "__rt_rtrim_mask",
                )
        }),
        RuntimeFnId::Sha1 => Some({
            crate::lower_inst::builtins::strings::lower_sha1(ctx, inst)
        }),
        RuntimeFnId::Sprintf => Some({
            crate::lower_inst::builtins::strings::lower_sprintf(ctx, inst)
        }),
        RuntimeFnId::Sscanf => Some({
            crate::lower_inst::builtins::strings::lower_sscanf(ctx, inst)
        }),
        RuntimeFnId::Addcslashes => Some({
            crate::lower_inst::builtins::strings::lower_binary_string_runtime(
                    ctx,
                    inst,
                    "addcslashes",
                    "__rt_addcslashes",
                )
        }),
        RuntimeFnId::StrContains => Some({
            crate::lower_inst::builtins::strings::lower_str_contains(ctx, inst)
        }),
        RuntimeFnId::StrEndsWith => Some({
            crate::lower_inst::builtins::strings::lower_binary_string_runtime(
                    ctx,
                    inst,
                    "str_ends_with",
                    "__rt_str_ends_with",
                )
        }),
        RuntimeFnId::StrGetcsv => Some({
            crate::lower_inst::builtins::io::lower_str_getcsv(ctx, inst)
        }),
        RuntimeFnId::StrIreplace => Some({
            crate::lower_inst::builtins::strings::lower_string_replace(
                    ctx,
                    inst,
                    "str_ireplace",
                    "__rt_str_ireplace",
                )
        }),
        RuntimeFnId::StrPad => Some({
            crate::lower_inst::builtins::strings::lower_str_pad(ctx, inst)
        }),
        RuntimeFnId::StrRepeat => Some({
            crate::lower_inst::builtins::strings::lower_str_repeat(ctx, inst)
        }),
        RuntimeFnId::StrReplace => Some({
            crate::lower_inst::builtins::strings::lower_string_replace(
                    ctx,
                    inst,
                    "str_replace",
                    "__rt_str_replace",
                )
        }),
        RuntimeFnId::StrSplit => Some({
            crate::lower_inst::builtins::strings::lower_str_split(ctx, inst)
        }),
        RuntimeFnId::StrStartsWith => Some({
            crate::lower_inst::builtins::strings::lower_binary_string_runtime(
                    ctx,
                    inst,
                    "str_starts_with",
                    "__rt_str_starts_with",
                )
        }),
        RuntimeFnId::Strcasecmp => Some({
            crate::lower_inst::builtins::strings::lower_binary_string_runtime(
                    ctx,
                    inst,
                    "strcasecmp",
                    "__rt_strcasecmp",
                )
        }),
        RuntimeFnId::Strcmp => Some({
            crate::lower_inst::builtins::strings::lower_binary_string_runtime(
                    ctx,
                    inst,
                    "strcmp",
                    "__rt_strcmp",
                )
        }),
        RuntimeFnId::Strncasecmp => Some({
            crate::lower_inst::builtins::strings::lower_length_limited_compare(
                    ctx,
                    inst,
                    "strncasecmp",
                    "__rt_strncasecmp",
                )
        }),
        RuntimeFnId::Strncmp => Some({
            crate::lower_inst::builtins::strings::lower_length_limited_compare(
                    ctx,
                    inst,
                    "strncmp",
                    "__rt_strncmp",
                )
        }),
        RuntimeFnId::StripTags => Some({
            crate::lower_inst::builtins::strings::lower_strip_tags(ctx, inst)
        }),
        RuntimeFnId::StripTagsLen => Some({
            crate::lower_inst::builtins::strings::lower_strip_tags_len(ctx, inst)
        }),
        RuntimeFnId::Stripos => Some({
            crate::lower_inst::builtins::strings::lower_string_position(
                    ctx,
                    inst,
                    "stripos",
                    "__rt_stripos",
                    crate::lower_inst::builtins::strings::StringPositionDirection::Forward,
                )
        }),
        RuntimeFnId::StrposInt => Some({
            crate::lower_inst::builtins::strings::lower_string_position_int(
                ctx,
                inst,
                "strpos",
                "__rt_strpos",
                crate::lower_inst::builtins::strings::StringPositionDirection::Forward,
            )
        }),
        RuntimeFnId::StriposInt => Some({
            crate::lower_inst::builtins::strings::lower_string_position_int(
                ctx,
                inst,
                "stripos",
                "__rt_stripos",
                crate::lower_inst::builtins::strings::StringPositionDirection::Forward,
            )
        }),
        RuntimeFnId::StrrposInt => Some({
            crate::lower_inst::builtins::strings::lower_string_position_int(
                ctx,
                inst,
                "strrpos",
                "__rt_strrpos",
                crate::lower_inst::builtins::strings::StringPositionDirection::Reverse,
            )
        }),
        RuntimeFnId::StrriposInt => Some({
            crate::lower_inst::builtins::strings::lower_string_position_int(
                ctx,
                inst,
                "strripos",
                "__rt_strripos",
                crate::lower_inst::builtins::strings::StringPositionDirection::Reverse,
            )
        }),
        RuntimeFnId::Strripos => Some({
            crate::lower_inst::builtins::strings::lower_string_position(
                    ctx,
                    inst,
                    "strripos",
                    "__rt_strripos",
                    crate::lower_inst::builtins::strings::StringPositionDirection::Reverse,
                )
        }),
        RuntimeFnId::Strpos => Some({
            crate::lower_inst::builtins::strings::lower_string_position(
                    ctx,
                    inst,
                    "strpos",
                    "__rt_strpos",
                    crate::lower_inst::builtins::strings::StringPositionDirection::Forward,
                )
        }),
        RuntimeFnId::Strrpos => Some({
            crate::lower_inst::builtins::strings::lower_string_position(
                    ctx,
                    inst,
                    "strrpos",
                    "__rt_strrpos",
                    crate::lower_inst::builtins::strings::StringPositionDirection::Reverse,
                )
        }),
        RuntimeFnId::StrSplitCount => Some({
            crate::lower_inst::builtins::strings::lower_str_split_count(ctx, inst)
        }),
        RuntimeFnId::Bin2HexLen => Some({
            crate::lower_inst::builtins::strings::lower_bin2hex_len(ctx, inst)
        }),
        RuntimeFnId::StrstrLen => Some({
            crate::lower_inst::builtins::strings::lower_strstr_len(ctx, inst)
        }),
        RuntimeFnId::Strpbrk => Some({
            crate::lower_inst::builtins::strings::lower_strpbrk(ctx, inst)
        }),
        RuntimeFnId::Strstr => Some({
            crate::lower_inst::builtins::strings::lower_strstr(ctx, inst)
        }),
        RuntimeFnId::Stristr => Some({
            crate::lower_inst::builtins::strings::lower_stristr(ctx, inst)
        }),
        RuntimeFnId::Strrchr => Some({
            crate::lower_inst::builtins::strings::lower_strrchr(ctx, inst)
        }),
        RuntimeFnId::Strspn => Some({
            crate::lower_inst::builtins::strings::lower_strspn(ctx, inst, false)
        }),
        RuntimeFnId::Strcspn => Some({
            crate::lower_inst::builtins::strings::lower_strspn(ctx, inst, true)
        }),
        RuntimeFnId::ParseUrl => Some({
            crate::lower_inst::builtins::strings::lower_parse_url(ctx, inst)
        }),
        RuntimeFnId::ParseUrlCount => Some({
            crate::lower_inst::builtins::strings::lower_parse_url_count(ctx, inst)
        }),
        RuntimeFnId::Substr => Some({
            crate::lower_inst::builtins::strings::lower_substr(ctx, inst)
        }),
        RuntimeFnId::Strnatcmp => Some({
            crate::lower_inst::builtins::strings::lower_strnatcmp(ctx, inst, false)
        }),
        RuntimeFnId::Strnatcasecmp => Some({
            crate::lower_inst::builtins::strings::lower_strnatcmp(ctx, inst, true)
        }),
        RuntimeFnId::StrIncrement => Some({
            crate::lower_inst::builtins::strings::lower_str_step(ctx, inst, false)
        }),
        RuntimeFnId::StrDecrement => Some({
            crate::lower_inst::builtins::strings::lower_str_step(ctx, inst, true)
        }),
        RuntimeFnId::StrShuffle => Some({
            crate::lower_inst::builtins::strings::lower_str_shuffle(ctx, inst)
        }),
        RuntimeFnId::SimilarText => Some({
            crate::lower_inst::builtins::strings::lower_similar_text(ctx, inst)
        }),
        RuntimeFnId::Hebrev => Some({
            crate::lower_inst::builtins::strings::lower_string_with_limit(
                ctx,
                inst,
                "hebrev",
                "__rt_hebrev",
                None,
            )
        }),
        RuntimeFnId::Metaphone => Some({
            crate::lower_inst::builtins::strings::lower_string_with_limit(
                ctx,
                inst,
                "metaphone",
                "__rt_metaphone",
                Some("metaphone(): Argument #2 ($max_phonemes) must be greater than or equal to 0"),
            )
        }),
        RuntimeFnId::Strcoll => Some({
            crate::lower_inst::builtins::strings::lower_strcoll(ctx, inst)
        }),
        RuntimeFnId::EscapeShellArg => Some({
            crate::lower_inst::builtins::strings::lower_escapeshell(ctx, inst, false)
        }),
        RuntimeFnId::EscapeShellCmd => Some({
            crate::lower_inst::builtins::strings::lower_escapeshell(ctx, inst, true)
        }),
        RuntimeFnId::HttpBuildQuery => Some({
            crate::lower_inst::builtins::arrays::lower_http_build_query(ctx, inst)
        }),
        RuntimeFnId::GetHtmlTranslationTable => Some({
            crate::lower_inst::builtins::strings::lower_get_html_translation_table(ctx, inst)
        }),
        RuntimeFnId::Unpack => Some({
            crate::lower_inst::builtins::strings::lower_unpack(ctx, inst)
        }),
        RuntimeFnId::Levenshtein => Some({
            crate::lower_inst::builtins::strings::lower_levenshtein(ctx, inst)
        }),
        RuntimeFnId::Strtok => Some({
            crate::lower_inst::builtins::strings::lower_strtok(ctx, inst)
        }),
        RuntimeFnId::ConvertUudecode => Some({
            crate::lower_inst::builtins::strings::lower_convert_uudecode(ctx, inst)
        }),
        RuntimeFnId::HtmlspecialcharsDecode => Some({
            crate::lower_inst::builtins::strings::lower_htmlspecialchars_decode(ctx, inst)
        }),
        RuntimeFnId::VersionCompare => Some({
            crate::lower_inst::builtins::strings::lower_version_compare(ctx, inst)
        }),
        RuntimeFnId::SubstrCompare => Some({
            crate::lower_inst::builtins::strings::lower_substr_compare(ctx, inst)
        }),
        RuntimeFnId::SubstrCount => Some({
            crate::lower_inst::builtins::strings::lower_substr_count(ctx, inst)
        }),
        RuntimeFnId::SubstrReplace => Some({
            crate::lower_inst::builtins::strings::lower_substr_replace(ctx, inst)
        }),
        RuntimeFnId::Trim => Some({
            crate::lower_inst::builtins::strings::lower_trim_like(
                    ctx,
                    inst,
                    "trim",
                    "__rt_trim",
                    "__rt_trim_mask",
                )
        }),
        RuntimeFnId::Ucfirst => Some({
            crate::lower_inst::builtins::strings::lower_ucfirst(ctx, inst)
        }),
        RuntimeFnId::Ucwords => Some({
            crate::lower_inst::builtins::strings::lower_ucwords(ctx, inst)
        }),
        RuntimeFnId::Vprintf => Some({
            crate::lower_inst::builtins::strings::lower_vprintf(ctx, inst)
        }),
        RuntimeFnId::Vsprintf => Some({
            crate::lower_inst::builtins::strings::lower_vsprintf(ctx, inst)
        }),
        RuntimeFnId::Wordwrap => Some({
            crate::lower_inst::builtins::strings::lower_wordwrap(ctx, inst)
        }),
        RuntimeFnId::ElephcGmmktimeRaw => Some({
            crate::lower_inst::builtins::system::lower_gmmktime(ctx, inst)
        }),
        RuntimeFnId::ElephcMktimeRaw => Some({
            crate::lower_inst::builtins::system::lower_mktime(ctx, inst)
        }),
        RuntimeFnId::ElephcStrtotimeRaw => Some({
            crate::lower_inst::builtins::system::lower_elephc_strtotime_raw(ctx, inst)
        }),
        RuntimeFnId::Checkdate => Some({
            crate::lower_inst::builtins::system::lower_checkdate(ctx, inst)
        }),
        RuntimeFnId::ClassAttributeArgs => Some({
            crate::lower_inst::builtins::attributes::lower_class_attribute_args(ctx, inst)
        }),
        _ => None,
    }
}

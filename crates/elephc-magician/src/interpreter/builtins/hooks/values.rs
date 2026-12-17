//! Purpose:
//! Already-evaluated argument dispatch hooks for eval builtins migrated into the
//! declarative registry.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry::eval_declared_builtin_values_call_from_scope`.
//!
//! Key details:
//! - Values hooks run after named/default argument binding has produced PHP
//!   parameter order.
//! - Runtime-cell coercions stay in the existing builtin result helpers.

use super::super::*;
use super::super::super::{
    ElephcEvalContext, ElephcEvalScope, EvalStatus, RuntimeCellHandle, RuntimeValueOps,
};
use super::arity::{one_arg, three_args, two_args};

/// Evaluated-argument dispatch hooks for migrated builtins.
#[derive(Clone, Copy)]
pub(in crate::interpreter) enum EvalValuesHook {
    /// Forwards a PHP alias to the binding of the builtin it aliases.
    Alias,
    /// Dispatches `array_sum(...)` and `array_product(...)`.
    ArrayAggregate,
    /// Dispatches non-mutating array and iterator builtins.
    Array,
    /// Dispatches by-value calls for mutating array builtins.
    ArrayMutating,
    /// Dispatches `array_flip(...)`.
    ArrayFlip,
    /// Dispatches `array_pad(...)`.
    ArrayPad,
    /// Dispatches `array_keys(...)`.
    ArrayKeys,
    /// Dispatches `array_rand(...)`.
    ArrayRand,
    /// Dispatches `array_reverse(...)`.
    ArrayReverse,
    /// Dispatches `array_search(...)` and `in_array(...)`.
    ArraySearch,
    /// Dispatches `array_slice(...)`.
    ArraySlice,
    /// Dispatches `array_unique(...)`.
    ArrayUnique,
    /// Dispatches `array_values(...)`.
    ArrayValues,
    /// Dispatches `base_convert(...)`.
    BaseConvert,
    /// Dispatches the six fixed-base conversions (`dechex`, `hexdec`, ...).
    BaseDigits,
    /// Dispatches the PHP BCMath procedural surface.
    Bcmath,
    /// Dispatches the `ext/gmp` procedural surface by forwarding to the compiled GMP prelude.
    Gmp,
    /// Dispatches the `ext/sodium` procedural surface by forwarding to the compiled prelude.
    Sodium,
    /// Dispatches `base64_decode(...)`.
    Base64Decode,
    /// Dispatches `highlight_string(...)` and `highlight_file(...)`.
    Highlight,
    /// Dispatches `parse_ini_file(...)` and `parse_ini_string(...)`.
    ParseIni,
    /// Dispatches `base64_encode(...)`.
    Base64Encode,
    /// Dispatches `bin2hex(...)`.
    Bin2Hex,
    /// Dispatches `chr(...)`.
    Chr,
    /// Dispatches `chunk_split(...)`.
    ChunkSplit,
    /// Dispatches `substr_count(...)`.
    SubstrCount,
    /// Dispatches `get_debug_type(...)`.
    GetDebugType,
    /// Dispatches the `password_*` API.
    PasswordApi,
    /// Dispatches `clamp(...)`.
    Clamp,
    /// Dispatches `count(...)` and `sizeof(...)`.
    Count,
    /// Dispatches core callable, constant, process-control, and debug-output builtins.
    Core,
    /// Dispatches `count_chars(...)`.
    CountChars,
    /// Dispatches `crc32(...)`.
    Crc32,
    /// Dispatches `ctype_*` predicates.
    Ctype,
    /// Dispatches filesystem and path builtins.
    Filesystem,
    /// Dispatches `filter_var(...)`.
    /// Dispatches the whole `ext/curl` easy-interface family (behind the `curl` Cargo
    /// feature; see `crate::interpreter::builtins::curl`'s module doc). One shared
    /// variant with internal name dispatch, mirroring `HashContext`/`Openssl`.
    #[cfg(feature = "curl")]
    Curl,
    /// Dispatches `acos(...)`.
    Acos,
    /// Dispatches `asin(...)`.
    Asin,
    /// Dispatches `atan(...)`.
    Atan,
    /// Dispatches `atan2(...)`.
    Atan2,
    /// Dispatches `cos(...)`.
    Cos,
    /// Dispatches `cosh(...)`.
    Cosh,
    /// Dispatches `deg2rad(...)`.
    Deg2rad,
    /// Dispatches `exp(...)`.
    Exp,
    /// Dispatches `hypot(...)`.
    Hypot,
    /// Dispatches `printf(...)`.
    Printf,
    /// Dispatches `sprintf(...)`.
    Sprintf,
    /// Dispatches `sscanf(...)`.
    Sscanf,
    /// Dispatches `vprintf(...)`.
    Vprintf,
    /// Dispatches `vsprintf(...)`.
    Vsprintf,
    /// Dispatches `gettype(...)`.
    Gettype,
    /// Dispatches `intval(...)`.
    Intval,
    /// Dispatches `is_bool(...)`.
    IsBool,
    /// Dispatches `is_countable(...)`.
    IsCountable,
    /// Dispatches `is_double(...)`.
    IsDouble,
    /// Dispatches `is_finite(...)`.
    IsFinite,
    /// Dispatches `is_float(...)`.
    IsFloat,
    /// Dispatches `is_infinite(...)`.
    IsInfinite,
    /// Dispatches `is_int(...)`.
    IsInt,
    /// Dispatches `is_integer(...)`.
    IsInteger,
    /// Dispatches `is_iterable(...)`.
    IsIterable,
    /// Dispatches `is_long(...)`.
    IsLong,
    /// Dispatches `is_nan(...)`.
    IsNan,
    /// Dispatches `is_numeric(...)`.
    IsNumeric,
    /// Dispatches `is_object(...)`.
    IsObject,
    /// Dispatches `is_real(...)`.
    IsReal,
    /// Dispatches `is_resource(...)`.
    IsResource,
    /// Dispatches `is_scalar(...)`.
    IsScalar,
    /// Dispatches `is_string(...)`.
    IsString,
    /// Dispatches `grapheme_strrev(...)`.
    GraphemeStrrev,
    /// Dispatches `str_rot13(...)`.
    StrRot13,
    /// Dispatches gzip/zlib string builtins.
    Gzip,
    /// Dispatches `hash_algos()`.
    HashAlgos,
    /// Dispatches incremental hash-context builtins.
    HashContext,
    /// Dispatches `hash_equals(...)`.
    HashEquals,
    /// Dispatches the rest of `ext/hash` by name: key derivation, file and stream
    /// digests, `hash_hmac_algos()` and the deprecated `mhash*` family.
    HashExtended,
    /// Dispatches one-shot hash digest builtins.
    HashOneShot,
    /// Dispatches `hex2bin(...)`.
    Hex2Bin,
    /// Dispatches HTML entity encode/decode builtins.
    HtmlEntity,
    /// Dispatches `intdiv(...)`.
    Intdiv,
    /// Dispatches `json_decode(...)`.
    JsonDecode,
    /// Dispatches `json_encode(...)`.
    JsonEncode,
    /// Dispatches `json_last_error()`.
    JsonLastError,
    /// Dispatches `json_last_error_msg()`.
    JsonLastErrorMsg,
    /// Dispatches `json_validate(...)`.
    JsonValidate,
    /// Dispatches PHP tokenization and token-name lookup through the shared engine.
    Tokenizer,
    /// Dispatches `log(...)`.
    Log,
    /// Dispatches `log2(...)`.
    Log2,
    /// Dispatches `log10(...)`.
    Log10,
    /// Dispatches `max(...)`.
    Max,
    /// Dispatches `min(...)`.
    Min,
    /// Dispatches network, host, environment, and process builtins.
    NetworkEnv,
    /// Dispatches PCNTL process-control builtins.
    Pcntl,
    /// Dispatches the `xml_*` / `xmlwriter_*` family by forwarding to the compiled xml prelude.
    Xml,
    /// Forwards the optional extension call to the compiled host prelude.
    HostPrelude,
    /// Forwards locale functions to the compiled host prelude.
    Locale,
    /// Forwards the tidy surface to the compiled host prelude.
    Tidy,
    /// Forwards the filter surface to the compiled host prelude.
    Filter,
    /// Forwards the ftp surface to the compiled host prelude.
    Ftp,
    /// Forwards the readline surface to the compiled host prelude.
    Readline,
    /// Dispatches `number_format(...)`.
    NumberFormat,
    /// Dispatches the bridge-backed OpenSSL cipher builtins.
    Openssl,
    /// Dispatches `ord(...)`.
    Ord,
    /// Dispatches `parse_url(...)`.
    ParseUrl,
    /// Dispatches `pi()`.
    Pi,
    /// Dispatches `mt_rand(...)`.
    MtRand,
    /// Dispatches `preg_quote(...)`.
    PregQuote,
    /// Dispatches `quotemeta(...)`.
    QuoteMeta,
    /// Dispatches `quoted_printable_encode(...)`.
    QuotedPrintableEncode,
    /// Dispatches `rad2deg(...)`.
    Rad2deg,
    /// Dispatches `rand(...)`.
    Rand,
    /// Dispatches `random_int(...)`.
    RandomInt,
    /// Dispatches `round(...)`.
    Round,
    /// Dispatches `range(...)`.
    Range,
    /// Dispatches `preg_filter(...)`.
    PregFilter,
    /// Dispatches `preg_grep(...)`.
    PregGrep,
    /// Dispatches `preg_last_error(...)`.
    PregLastError,
    /// Dispatches `preg_last_error_msg(...)`.
    PregLastErrorMsg,
    /// Dispatches `preg_match(...)`.
    PregMatch,
    /// Dispatches `preg_match_all(...)`.
    PregMatchAll,
    /// Dispatches `preg_replace(...)`.
    PregReplace,
    /// Dispatches `preg_replace_callback(...)`.
    PregReplaceCallback,
    /// Dispatches `preg_replace_callback_array(...)`.
    PregReplaceCallbackArray,
    /// Dispatches `preg_split(...)`.
    PregSplit,
    /// Dispatches `buffer_free(...)`.
    BufferFree,
    /// Dispatches `buffer_len(...)`.
    BufferLen,
    /// Dispatches `buffer_new(...)`.
    BufferNew,
    /// Dispatches `buffer_ptr(...)`.
    BufferPtr,
    /// Dispatches `ptr(...)`.
    Ptr,
    /// Dispatches `ptr_get(...)`.
    PtrGet,
    /// Dispatches `ptr_is_null(...)`.
    PtrIsNull,
    /// Dispatches `ptr_null()`.
    PtrNull,
    /// Dispatches `ptr_offset(...)`.
    PtrOffset,
    /// Dispatches `ptr_read8(...)`.
    PtrRead8,
    /// Dispatches `ptr_read16(...)`.
    PtrRead16,
    /// Dispatches `ptr_read32(...)`.
    PtrRead32,
    /// Dispatches `ptr_read_f32(...)`.
    PtrReadF32,
    /// Dispatches `ptr_read_f64(...)`.
    PtrReadF64,
    /// Dispatches `ptr_read_string(...)`.
    PtrReadString,
    /// Dispatches `ptr_set(...)`.
    PtrSet,
    /// Dispatches `ptr_sizeof(...)`.
    PtrSizeof,
    /// Dispatches `ptr_write8(...)`.
    PtrWrite8,
    /// Dispatches `ptr_write16(...)`.
    PtrWrite16,
    /// Dispatches `ptr_write32(...)`.
    PtrWrite32,
    /// Dispatches `ptr_write_f32(...)`.
    PtrWriteF32,
    /// Dispatches `ptr_write_f64(...)`.
    PtrWriteF64,
    /// Dispatches `ptr_write_string(...)`.
    PtrWriteString,
    /// Dispatches by-value `settype(...)` callable calls.
    Settype,
    /// Dispatches `addslashes(...)` and `stripslashes(...)`.
    Addcslashes,
    Slashes,
    /// Dispatches `strip_tags(...)`.
    StripTags,
    /// Dispatches `sin(...)`.
    Sin,
    /// Dispatches `sinh(...)`.
    Sinh,
    /// Dispatches `acosh(...)`.
    Acosh,
    /// Dispatches `asinh(...)`.
    Asinh,
    /// Dispatches `atanh(...)`.
    Atanh,
    /// Dispatches `expm1(...)`.
    Expm1,
    /// Dispatches `log1p(...)`.
    Log1p,
    /// Dispatches `fpow(...)`.
    Fpow,
    /// Dispatches string ASCII case-conversion builtins.
    StringCase,
    /// Dispatches byte-string comparisons with and without a length limit.
    StringCompare,
    /// Dispatches string position builtins.
    StringPosition,
    /// Dispatches string search predicate builtins.
    StringSearch,
    /// Dispatches `explode(...)`, `implode(...)` and its `join(...)` alias.
    StringSplitJoin,
    /// Dispatches stream boolean predicate builtins.
    StreamBoolPredicate,
    /// Dispatches stream introspection list builtins.
    StreamIntrospection,
    /// Dispatches `str_pad(...)`.
    StrPad,
    /// Dispatches `str_replace(...)` and `str_ireplace(...)`.
    StrReplace,
    /// Dispatches `str_split(...)`.
    StrSplit,
    /// Dispatches `str_word_count(...)`.
    StrWordCount,
    /// Dispatches the whole `iconv*` extension family and the `elephc-iconv`-backed
    /// `mb_strtoupper(...)` / `mb_strtolower(...)` pair.
    Iconv,
    /// Dispatches `strlen(...)` and `mb_strlen(...)`.
    Strlen,
    /// Dispatches `str_getcsv(...)`.
    StrGetcsv,
    /// Dispatches `str_repeat(...)`.
    StrRepeat,
    /// Dispatches `strval(...)`.
    Strval,
    /// Dispatches `strtr(...)`.
    Strtr,
    /// Dispatches `strpbrk(...)`.
    Strpbrk,
    /// Dispatches `strstr(...)`.
    Strstr,
    /// Dispatches `stristr(...)`.
    Stristr,
    /// Dispatches `substr(...)`.
    Substr,
    /// Dispatches `substr_replace(...)`.
    SubstrReplace,
    /// Dispatches symbol, class metadata, SPL, and language-construct probes.
    Symbols,
    /// Dispatches `tan(...)`.
    Tan,
    /// Dispatches `tanh(...)`.
    Tanh,
    /// Dispatches date, time, and sleep builtins.
    Time,
    /// Dispatches trim-family builtins.
    TrimLike,
    /// Dispatches `ucwords(...)`.
    Ucwords,
    /// Dispatches `nl2br(...)`.
    Nl2br,
    /// Dispatches `wordwrap(...)`.
    Wordwrap,
    /// Dispatches URL decode builtins.
    UrlDecode,
    /// Dispatches URL encode builtins.
    UrlEncode,
}

impl EvalValuesHook {
    /// Runs an evaluated-argument builtin call through the migrated hook.
    pub(in crate::interpreter) fn call(
        self,
        name: &str,
        evaluated_args: &[RuntimeCellHandle],
        lexical_scope: Option<&ElephcEvalScope>,
        context: &mut ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        match self {
            Self::Alias => {
                super::alias::from_values(name, evaluated_args, lexical_scope, context, values)
            }
            Self::Acos => one_arg(evaluated_args, values, eval_acos_result),
            Self::ArrayAggregate
            | Self::Array
            | Self::ArrayMutating
            | Self::ArrayFlip
            | Self::ArrayPad
            | Self::ArrayKeys
            | Self::ArrayRand
            | Self::ArrayReverse
            | Self::ArraySearch
            | Self::ArraySlice
            | Self::ArrayUnique
            | Self::ArrayValues
            | Self::Count
            | Self::Range => {
                eval_array_declared_values_result(
                    name,
                    evaluated_args,
                    lexical_scope,
                    context,
                    values,
                )
            }
            Self::Asin => one_arg(evaluated_args, values, eval_asin_result),
            Self::Atan => one_arg(evaluated_args, values, eval_atan_result),
            Self::Atan2 => two_args(evaluated_args, values, eval_atan2_result),
            Self::BaseConvert => three_args(evaluated_args, values, eval_base_convert_result),
            Self::BaseDigits => one_arg(evaluated_args, values, |value, values| {
                eval_base_digits_result(name, value, values)
            }),
            Self::Bcmath => eval_bcmath_values_result(name, evaluated_args, context, values),
            Self::Gmp => eval_gmp_values_result(name, evaluated_args, context, values),
            Self::Sodium => eval_sodium_values_result(name, evaluated_args, context, values),
            Self::Base64Decode => match evaluated_args {
                [value] => eval_base64_decode_result(*value, false, values),
                [value, strict] => {
                    let strict = values.truthy(*strict)?;
                    eval_base64_decode_result(*value, strict, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Highlight => eval_highlight_values(name, evaluated_args, values),
            Self::ParseIni => eval_parse_ini_values(name, evaluated_args, context, values),
            Self::Base64Encode => one_arg(evaluated_args, values, eval_base64_encode_result),
            Self::Bin2Hex => one_arg(evaluated_args, values, eval_bin2hex_result),
            Self::Chr => one_arg(evaluated_args, values, eval_chr_result),
            Self::ChunkSplit => match evaluated_args {
                [subject] => eval_chunk_split_result(*subject, None, None, values),
                [subject, length] => {
                    eval_chunk_split_result(*subject, Some(*length), None, values)
                }
                [subject, length, separator] => {
                    eval_chunk_split_result(*subject, Some(*length), Some(*separator), values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::SubstrCount => eval_substr_count_values(evaluated_args, context, values),
            Self::GetDebugType => eval_get_debug_type_values(evaluated_args, context, values),
            Self::PasswordApi => eval_password_api_values(name, evaluated_args, context, values),
            Self::Clamp => three_args(evaluated_args, values, eval_clamp_result),
            Self::Core => {
                eval_core_values_result(name, evaluated_args, lexical_scope, context, values)
            }
            Self::Cos => one_arg(evaluated_args, values, eval_cos_result),
            Self::Cosh => one_arg(evaluated_args, values, eval_cosh_result),
            Self::CountChars => match evaluated_args {
                [subject] => eval_count_chars_result(*subject, None, context, values),
                [subject, mode] => {
                    eval_count_chars_result(*subject, Some(*mode), context, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Crc32 => one_arg(evaluated_args, values, eval_crc32_result),
            Self::Ctype => one_arg(evaluated_args, values, |value, values| {
                eval_ctype_named_result(name, value, context, values)
            }),
            Self::Deg2rad => one_arg(evaluated_args, values, eval_deg2rad_result),
            Self::Exp => one_arg(evaluated_args, values, eval_exp_result),
            Self::Filesystem => eval_filesystem_values_result(name, evaluated_args, context, values),
            #[cfg(feature = "curl")]
            Self::Curl => eval_curl_declared_values_result(name, evaluated_args, context, values),
            Self::Gettype => one_arg(evaluated_args, values, eval_gettype_result),
            Self::Hypot => two_args(evaluated_args, values, eval_hypot_result),
            Self::Intval => match evaluated_args {
                [value] => eval_intval_result(*value, None, values),
                [value, base] => eval_intval_result(*value, Some(*base), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::IsBool => one_arg(evaluated_args, values, eval_is_bool_result),
            Self::IsCountable => one_arg(evaluated_args, values, |value, values| {
                eval_is_countable_result(value, context, values)
            }),
            Self::IsDouble => one_arg(evaluated_args, values, eval_is_double_result),
            Self::IsFinite => one_arg(evaluated_args, values, eval_is_finite_result),
            Self::IsFloat => one_arg(evaluated_args, values, eval_is_float_result),
            Self::IsInfinite => one_arg(evaluated_args, values, eval_is_infinite_result),
            Self::IsInt => one_arg(evaluated_args, values, eval_is_int_result),
            Self::IsInteger => one_arg(evaluated_args, values, eval_is_integer_result),
            Self::IsIterable => one_arg(evaluated_args, values, |value, values| {
                eval_is_iterable_result(value, context, values)
            }),
            Self::IsLong => one_arg(evaluated_args, values, eval_is_long_result),
            Self::IsNan => one_arg(evaluated_args, values, eval_is_nan_result),
            Self::IsNumeric => one_arg(evaluated_args, values, eval_is_numeric_result),
            Self::IsObject => one_arg(evaluated_args, values, eval_is_object_result),
            Self::IsReal => one_arg(evaluated_args, values, eval_is_real_result),
            Self::IsResource => one_arg(evaluated_args, values, eval_is_resource_result),
            Self::IsScalar => one_arg(evaluated_args, values, eval_is_scalar_result),
            Self::IsString => one_arg(evaluated_args, values, eval_is_string_result),
            Self::GraphemeStrrev => one_arg(evaluated_args, values, eval_grapheme_strrev_result),
            Self::StrRot13 => one_arg(evaluated_args, values, eval_str_rot13_result),
            Self::Gzip => match name {
                "gzcompress" => eval_gzcompress_result(evaluated_args, values),
                "gzdeflate" => eval_gzdeflate_result(evaluated_args, values),
                "gzinflate" => eval_gzinflate_result(evaluated_args, values),
                "gzuncompress" => eval_gzuncompress_result(evaluated_args, values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::HashAlgos => eval_hash_algos_declared_values_result(evaluated_args, values),
            Self::HashContext => match name {
                "hash_copy" => {
                    eval_hash_copy_declared_values_result(evaluated_args, context, values)
                }
                "hash_final" => {
                    eval_hash_final_declared_values_result(evaluated_args, context, values)
                }
                "hash_init" => {
                    eval_hash_init_declared_values_result(evaluated_args, context, values)
                }
                "hash_update" => {
                    eval_hash_update_declared_values_result(evaluated_args, context, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::HashEquals => two_args(evaluated_args, values, eval_hash_equals_result),
            Self::HashExtended => {
                eval_hash_extended_values_result(name, evaluated_args, context, values)
            }
            Self::HashOneShot => match name {
                "hash" => eval_hash_result(evaluated_args, context, values),
                "hash_file" => eval_hash_file_result(evaluated_args, context, values),
                "hash_hmac" => eval_hash_hmac_result(evaluated_args, values),
                "md5" => eval_md5_result(evaluated_args, values),
                "sha1" => eval_sha1_result(evaluated_args, values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Hex2Bin => one_arg(evaluated_args, values, eval_hex2bin_result),
            Self::HtmlEntity => {
                // All three accept the optional flags/encoding args; like the static
                // runtime they are accepted without effect (ENT_QUOTES). `html_entity_decode`
                // must be here too: excluded, the ordinary three-argument php call was an
                // uncatchable eval fatal while the compiled backend accepted it.
                let value = match evaluated_args {
                    [value] | [value, _] | [value, _, _] => *value,
                    // php's fourth `$double_encode`, which the AOT contract also accepts.
                    [value, flags, _, double_encode] if name == "htmlspecialchars" => {
                        if !values.truthy(*double_encode)? {
                            let flags = eval_int_value(*flags, values)?;
                            return eval_htmlspecialchars_keeping_entities(*value, flags, values);
                        }
                        *value
                    }
                    _ => return Err(EvalStatus::RuntimeFatal),
                };
                let flags = match evaluated_args.get(1) {
                    Some(flags) => eval_int_value(*flags, values)?,
                    None => EVAL_ENT_DEFAULT_FLAGS,
                };
                match name {
                    "html_entity_decode" => eval_html_entity_decode_result(value, values),
                    "htmlentities" => eval_htmlentities_result_with_flags(value, flags, values),
                    "htmlspecialchars" => eval_htmlspecialchars_with_flags(value, flags, values),
                    _ => Err(EvalStatus::RuntimeFatal),
                }
            }
            Self::Intdiv => two_args(evaluated_args, values, eval_intdiv_result),
            Self::JsonDecode => eval_json_decode_values_result(evaluated_args, context, values),
            Self::JsonEncode => eval_json_encode_values_result(evaluated_args, context, values),
            Self::JsonLastError => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                eval_json_last_error_result(context, values)
            }
            Self::JsonLastErrorMsg => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                eval_json_last_error_msg_result(context, values)
            }
            Self::JsonValidate => eval_json_validate_values_result(evaluated_args, context, values),
            Self::Tokenizer => eval_tokenizer_values(name, evaluated_args, context, values),
            Self::Log => match evaluated_args {
                [num] => eval_log_result(*num, None, values),
                [num, base] => eval_log_result(*num, Some(*base), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Log2 => one_arg(evaluated_args, values, eval_log2_result),
            Self::Log10 => one_arg(evaluated_args, values, eval_log10_result),
            Self::Max => eval_max_result(evaluated_args, values),
            Self::Min => eval_min_result(evaluated_args, values),
            Self::MtRand => eval_mt_rand_values_result(evaluated_args, values),
            Self::NetworkEnv => {
                eval_network_env_values_result(name, evaluated_args, context, values)
            }
            Self::Pcntl => eval_pcntl_values_result(name, evaluated_args, context, values),
            Self::HostPrelude => eval_host_prelude_values_result(name, evaluated_args, context, values),
            Self::Locale => eval_locale_values_result(name, evaluated_args, context, values),
            Self::Xml => eval_xml_values_result(name, evaluated_args, context, values),
            Self::Tidy => eval_tidy_values_result(name, evaluated_args, context, values),
            Self::Filter => eval_filter_values_result(name, evaluated_args, context, values),
            Self::Ftp => eval_ftp_values_result(name, evaluated_args, context, values),
            Self::Readline => eval_readline_values_result(name, evaluated_args, context, values),
            Self::NumberFormat => {
                eval_number_format_declared_values_result(evaluated_args, values)
            }
            Self::Openssl => {
                eval_openssl_declared_values_result(name, evaluated_args, context, values)
            }
            Self::Ord => one_arg(evaluated_args, values, eval_ord_result),
            Self::ParseUrl => {
                eval_parse_url_declared_values_result(evaluated_args, context, values)
            }
            Self::Pi => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                eval_pi_result(values)
            }
            Self::Printf => eval_printf_result(evaluated_args, context, values),
            Self::PregQuote => eval_preg_quote_values(evaluated_args, values),
            Self::QuoteMeta => one_arg(evaluated_args, values, eval_quotemeta_result),
            Self::QuotedPrintableEncode => {
                one_arg(evaluated_args, values, eval_quoted_printable_encode_result)
            }
            Self::Rad2deg => one_arg(evaluated_args, values, eval_rad2deg_result),
            Self::Rand => eval_rand_values_result(evaluated_args, values),
            Self::RandomInt => eval_random_int_values_result(evaluated_args, values),
            Self::Round => match evaluated_args {
                [value] => eval_round_result(*value, None, None, values),
                [value, precision] => eval_round_result(*value, Some(*precision), None, values),
                [value, precision, mode] => {
                    eval_round_result(*value, Some(*precision), Some(*mode), values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::PregMatch => eval_preg_match_values_result(evaluated_args, context, values),
            Self::PregMatchAll => eval_preg_match_all_values_result(evaluated_args, context, values),
            Self::PregReplace => eval_preg_replace_values_result(evaluated_args, context, values),
            Self::PregFilter => eval_preg_filter_values_result(evaluated_args, context, values),
            Self::PregGrep => eval_preg_grep_values_result(evaluated_args, context, values),
            Self::PregReplaceCallbackArray => {
                eval_preg_replace_callback_array_values_result(evaluated_args, context, values)
            }
            Self::PregReplaceCallback => {
                eval_preg_replace_callback_values_result(
                    evaluated_args,
                    lexical_scope,
                    context,
                    values,
                )
            }
            Self::PregLastError => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                eval_preg_last_error_result(values)
            }
            Self::PregLastErrorMsg => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                eval_preg_last_error_msg_result(values)
            }
            Self::PregSplit => eval_preg_split_values_result(evaluated_args, values),
            Self::BufferFree => eval_buffer_free_values_result(evaluated_args, values),
            Self::BufferLen => eval_buffer_len_values_result(evaluated_args, values),
            Self::BufferNew => eval_buffer_new_values_result(evaluated_args, values),
            Self::BufferPtr => eval_buffer_ptr_values_result(evaluated_args, values),
            Self::Ptr => eval_ptr_values_result(evaluated_args),
            Self::PtrGet => eval_ptr_get_values_result(evaluated_args, values),
            Self::PtrIsNull => eval_ptr_is_null_values_result(evaluated_args, values),
            Self::PtrNull => eval_ptr_null_values_result(evaluated_args, values),
            Self::PtrOffset => eval_ptr_offset_values_result(evaluated_args, values),
            Self::PtrRead8 => eval_ptr_read8_values_result(evaluated_args, values),
            Self::PtrRead16 => eval_ptr_read16_values_result(evaluated_args, values),
            Self::PtrRead32 => eval_ptr_read32_values_result(evaluated_args, values),
            Self::PtrReadF32 => eval_ptr_read_f32_values_result(evaluated_args, values),
            Self::PtrReadF64 => eval_ptr_read_f64_values_result(evaluated_args, values),
            Self::PtrReadString => eval_ptr_read_string_values_result(evaluated_args, values),
            Self::PtrSet => eval_ptr_set_values_result(evaluated_args, values),
            Self::PtrSizeof => eval_ptr_sizeof_values_result(evaluated_args, context, values),
            Self::PtrWrite8 => eval_ptr_write8_values_result(evaluated_args, values),
            Self::PtrWrite16 => eval_ptr_write16_values_result(evaluated_args, values),
            Self::PtrWrite32 => eval_ptr_write32_values_result(evaluated_args, values),
            Self::PtrWriteF32 => eval_ptr_write_f32_values_result(evaluated_args, values),
            Self::PtrWriteF64 => eval_ptr_write_f64_values_result(evaluated_args, values),
            Self::PtrWriteString => eval_ptr_write_string_values_result(evaluated_args, values),
            Self::Settype => eval_settype_values_result(evaluated_args, values),
            Self::Sin => one_arg(evaluated_args, values, eval_sin_result),
            Self::Sinh => one_arg(evaluated_args, values, eval_sinh_result),
            Self::Acosh => one_arg(evaluated_args, values, eval_acosh_result),
            Self::Asinh => one_arg(evaluated_args, values, eval_asinh_result),
            Self::Atanh => one_arg(evaluated_args, values, eval_atanh_result),
            Self::Expm1 => one_arg(evaluated_args, values, eval_expm1_result),
            Self::Log1p => one_arg(evaluated_args, values, eval_log1p_result),
            Self::Fpow => two_args(evaluated_args, values, eval_fpow_result),
            Self::Addcslashes => two_args(evaluated_args, values, eval_addcslashes_result),
            Self::Slashes => one_arg(evaluated_args, values, |value, values| match name {
                "addslashes" => eval_addslashes_result(value, values),
                "stripslashes" => eval_stripslashes_result(value, values),
                _ => Err(EvalStatus::RuntimeFatal),
            }),
            Self::StripTags => eval_strip_tags_values_result(evaluated_args, context, values),
            Self::Sprintf => eval_sprintf_result(evaluated_args, context, values),
            Self::Sscanf => eval_sscanf_values_result(evaluated_args, values),
            Self::StringCase => one_arg(evaluated_args, values, |value, values| match name {
                "lcfirst" => eval_lcfirst_result(value, values),
                "strtolower" => eval_strtolower_result(value, values),
                "strtoupper" => eval_strtoupper_result(value, values),
                "ucfirst" => eval_ucfirst_result(value, values),
                _ => Err(EvalStatus::RuntimeFatal),
            }),
            Self::StringCompare => match name {
                "strcasecmp" => two_args(evaluated_args, values, eval_strcasecmp_result),
                "strcmp" => two_args(evaluated_args, values, eval_strcmp_result),
                "strncasecmp" => {
                    let [left, right, length] = evaluated_args else {
                        return Err(EvalStatus::RuntimeFatal);
                    };
                    eval_strncasecmp_result(*left, *right, *length, context, values)
                }
                "strncmp" => {
                    let [left, right, length] = evaluated_args else {
                        return Err(EvalStatus::RuntimeFatal);
                    };
                    eval_strncmp_result(*left, *right, *length, context, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::StringPosition => {
                let (haystack, needle, offset) = match evaluated_args {
                    [haystack, needle] => (*haystack, *needle, None),
                    [haystack, needle, offset] => (*haystack, *needle, Some(*offset)),
                    _ => return Err(EvalStatus::RuntimeFatal),
                };
                match name {
                    "stripos" => eval_stripos_result(haystack, needle, offset, values),
                    "strpos" => eval_strpos_result(haystack, needle, offset, values),
                    "strripos" => eval_strripos_result(haystack, needle, offset, values),
                    "strrpos" => eval_strrpos_result(haystack, needle, offset, values),
                    _ => Err(EvalStatus::RuntimeFatal),
                }
            }
            Self::StringSearch => two_args(evaluated_args, values, |haystack, needle, values| {
                match name {
                    "str_contains" => eval_str_contains_result(haystack, needle, values),
                    "str_ends_with" => eval_str_ends_with_result(haystack, needle, values),
                    "str_starts_with" => eval_str_starts_with_result(haystack, needle, values),
                    _ => Err(EvalStatus::RuntimeFatal),
                }
            }),
            Self::StringSplitJoin => match name {
                "explode" => eval_explode_declared_values_result(evaluated_args, values),
                "implode" => eval_implode_declared_values_result(evaluated_args, context, values),
                "join" => eval_join_declared_values_result(evaluated_args, context, values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::StreamBoolPredicate => one_arg(evaluated_args, values, |stream, values| {
                match name {
                    "stream_is_local" => eval_stream_is_local_result(stream, values),
                    "stream_supports_lock" => eval_stream_supports_lock_result(stream, values),
                    _ => Err(EvalStatus::RuntimeFatal),
                }
            }),
            Self::StreamIntrospection => {
                if !evaluated_args.is_empty() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                match name {
                    "stream_get_filters" => eval_stream_get_filters_result(context, values),
                    "stream_get_transports" => eval_stream_get_transports_result(context, values),
                    "stream_get_wrappers" => eval_stream_get_wrappers_result(context, values),
                    _ => Err(EvalStatus::RuntimeFatal),
                }
            }
            Self::StrPad => match evaluated_args {
                [value, length] => eval_str_pad_result(*value, *length, None, None, values),
                [value, length, pad_string] => {
                    eval_str_pad_result(*value, *length, Some(*pad_string), None, values)
                }
                [value, length, pad_string, pad_type] => {
                    eval_str_pad_result(*value, *length, Some(*pad_string), Some(*pad_type), values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::StrReplace => {
                three_args(evaluated_args, values, |search, replace, subject, values| {
                    match name {
                        "str_ireplace" => {
                            eval_str_ireplace_result(search, replace, subject, values)
                        }
                        "str_replace" => {
                            eval_str_replace_result(name, search, replace, subject, values)
                        }
                        _ => Err(EvalStatus::RuntimeFatal),
                    }
                })
            }
            Self::StrSplit => match evaluated_args {
                [value] => eval_str_split_result(*value, None, values),
                [value, length] => eval_str_split_result(*value, Some(*length), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::StrWordCount => match evaluated_args {
                [subject] => eval_str_word_count_result(*subject, None, None, context, values),
                [subject, format] => {
                    eval_str_word_count_result(*subject, Some(*format), None, context, values)
                }
                [subject, format, characters] => eval_str_word_count_result(
                    *subject,
                    Some(*format),
                    Some(*characters),
                    context,
                    values,
                ),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Iconv => eval_iconv_values(name, evaluated_args, context, values),
            Self::Strlen => match name {
                "strlen" => one_arg(evaluated_args, values, eval_strlen_result),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::StrGetcsv => eval_str_getcsv_values_result(evaluated_args, context, values),
            Self::StrRepeat => two_args(evaluated_args, values, eval_str_repeat_result),
            Self::Strval => one_arg(evaluated_args, values, |value, values| {
                eval_strval_result(value, context, values)
            }),
            Self::Strtr => match evaluated_args {
                [subject, from] => eval_strtr_result(*subject, *from, None, values),
                [subject, from, to] => eval_strtr_result(*subject, *from, Some(*to), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Strpbrk => match evaluated_args {
                [string, characters] => eval_strpbrk_result(*string, *characters, context, values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Strstr => match evaluated_args {
                [haystack, needle] => eval_strstr_result(*haystack, *needle, false, values),
                [haystack, needle, before_needle] => {
                    let before_needle = values.truthy(*before_needle)?;
                    eval_strstr_result(*haystack, *needle, before_needle, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Stristr => match evaluated_args {
                [haystack, needle] => eval_stristr_result(*haystack, *needle, false, values),
                [haystack, needle, before_needle] => {
                    let before_needle = values.truthy(*before_needle)?;
                    eval_stristr_result(*haystack, *needle, before_needle, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Substr => match evaluated_args {
                [value, offset] => eval_substr_result(*value, *offset, None, values),
                [value, offset, length] => {
                    eval_substr_result(*value, *offset, Some(*length), values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::SubstrReplace => match evaluated_args {
                [value, replace, offset] => {
                    eval_substr_replace_result(*value, *replace, *offset, None, values)
                }
                [value, replace, offset, length] => {
                    eval_substr_replace_result(*value, *replace, *offset, Some(*length), values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Symbols => eval_symbols_values_result(name, evaluated_args, context, values),
            Self::Tan => one_arg(evaluated_args, values, eval_tan_result),
            Self::Tanh => one_arg(evaluated_args, values, eval_tanh_result),
            Self::Time => eval_time_values_result(name, evaluated_args, context, values),
            Self::TrimLike => match (name, evaluated_args) {
                ("chop", [value]) => eval_chop_result(*value, None, values),
                ("chop", [value, mask]) => eval_chop_result(*value, Some(*mask), values),
                ("ltrim", [value]) => eval_ltrim_result(*value, None, values),
                ("ltrim", [value, mask]) => eval_ltrim_result(*value, Some(*mask), values),
                ("rtrim", [value]) => eval_rtrim_result(*value, None, values),
                ("rtrim", [value, mask]) => eval_rtrim_result(*value, Some(*mask), values),
                ("trim", [value]) => eval_trim_result(*value, None, values),
                ("trim", [value, mask]) => eval_trim_result(*value, Some(*mask), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Ucwords => match evaluated_args {
                [value] => eval_ucwords_result(*value, None, values),
                [value, separators] => eval_ucwords_result(*value, Some(*separators), values),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Vprintf => eval_vprintf_result(evaluated_args, context, values),
            Self::Vsprintf => eval_vsprintf_result(evaluated_args, context, values),
            Self::Nl2br => match evaluated_args {
                [value] => eval_nl2br_result(*value, true, values),
                [value, use_xhtml] => {
                    let use_xhtml = values.truthy(*use_xhtml)?;
                    eval_nl2br_result(*value, use_xhtml, values)
                }
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::Wordwrap => match evaluated_args {
                [value] => eval_wordwrap_result(*value, None, None, None, values),
                [value, width] => eval_wordwrap_result(*value, Some(*width), None, None, values),
                [value, width, break_string] => {
                    eval_wordwrap_result(*value, Some(*width), Some(*break_string), None, values)
                }
                [value, width, break_string, cut] => eval_wordwrap_result(
                    *value,
                    Some(*width),
                    Some(*break_string),
                    Some(*cut),
                    values,
                ),
                _ => Err(EvalStatus::RuntimeFatal),
            },
            Self::UrlDecode => one_arg(evaluated_args, values, |value, values| match name {
                "rawurldecode" => eval_rawurldecode_result(value, values),
                "urldecode" => eval_urldecode_result(value, values),
                _ => Err(EvalStatus::RuntimeFatal),
            }),
            Self::UrlEncode => one_arg(evaluated_args, values, |value, values| match name {
                "rawurlencode" => eval_rawurlencode_result(value, values),
                "urlencode" => eval_urlencode_result(value, values),
                _ => Err(EvalStatus::RuntimeFatal),
            }),
        }
    }
}

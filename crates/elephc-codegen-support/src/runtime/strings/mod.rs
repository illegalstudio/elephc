//! Purpose:
//! Collects string, formatting, encoding, hashing, and resource string runtime emitters.
//! The module owns re-export wiring for helpers that operate on PHP pointer/length string pairs.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` during the string runtime section.
//!
//! Key details:
//! - String helpers use PHP pointer/length pairs and target ABI return registers; heap-backed results must remain refcount-compatible.

pub mod itoa;
pub mod offset_warning;
pub mod concat;
pub mod str_append;
pub mod concat_scratch;
pub mod strbuf;
pub mod ftoa;
pub mod php_num_scan;
pub mod str_eq;
pub mod str_loose_eq;
pub mod str_smart_cmp;
pub mod locale_strtod;
pub mod str_to_number;
pub mod numeric_value;
pub mod str_to_int;
pub mod str_to_int_base;
pub mod number_format;
pub mod atoi;
pub mod grapheme_strrev;
pub mod strcopy;
pub mod str_inc_dec;
pub mod str_new_owned;
pub mod str_persist;
pub mod strtolower;
pub mod ascii_case;
pub mod strtoupper;
pub mod trim;
pub mod ltrim;
pub mod rtrim;
pub mod strpos;
pub mod strrchr;
pub mod strrpos;
pub mod strspn;
pub mod html_translation_data;
pub mod html_translation_table;
pub mod http_build_query;
pub mod unpack;
pub mod strcoll;
pub mod escapeshell;
pub mod metaphone;
pub mod hebrev;
pub mod strtok;
pub mod similar_text;
pub mod version_compare;
pub mod htmlspecialchars_decode;
pub mod levenshtein;
pub mod soundex;
pub mod uudecode;
pub mod uuencode;
pub mod str_shuffle;
pub mod str_increment;
pub mod escape_decode;
pub mod utf8_latin1;
pub mod substr_compare;
pub mod strstr_len;
pub mod strpbrk;
pub mod stripos;
pub mod strripos;
pub mod str_repeat;
pub mod strrev;
pub mod str_rot13;
pub mod chr;
pub mod strcmp;
pub mod strcasecmp;
pub mod strnatcmp;
pub mod strncmp;
pub mod strncasecmp;
pub mod str_starts_with;
pub mod str_ends_with;
pub mod str_replace;
pub mod explode;
pub mod implode;
pub mod implode_cast;
pub mod implode_bool;
pub mod implode_float;
pub mod implode_int;
pub mod ucwords;
pub mod str_ireplace;
pub mod substr_count;
pub mod substr_replace;
pub mod str_offset_set;
pub mod str_pad;
pub mod str_split;
pub mod str_split_count;
pub mod str_word_count;
pub mod addslashes;
pub mod addcslashes;
pub mod stripslashes;
pub mod nl2br;
pub mod base_convert;
pub mod chunk_split;
pub mod chunk_split_len;
pub mod count_chars;
pub mod count_chars_distinct;
pub mod strtr;
pub mod quotemeta;
pub mod quoted_printable_encode;
pub mod wordwrap;
pub mod bin2hex;
pub mod bin2hex_len;
pub mod base_to_number;
pub mod dec_to_base;
pub mod hex2bin;
pub mod inet_ntop;
pub mod inet_pton;
pub mod ip2long;
pub mod long2ip;
pub mod htmlspecialchars;
pub mod html_entity_decode;
pub mod strip_tags;
pub mod urlencode;
pub mod urldecode;
pub mod rawurlencode;
pub mod base64_encode;
pub mod base64_decode;
pub mod base64_decode_len;
pub mod sprintf;
pub mod sprintf_mixed_cast;
pub mod sprintf_pack_mixed;
pub mod sprintf_x86_64;
pub mod vsprintf;
pub mod md5;
pub mod sha1;
pub mod crc32;
pub mod ctype;
pub mod iconv;
pub mod mbstring;
pub mod hash;
pub mod hash_algos;
pub mod hash_context;
pub mod hash_equals;
pub mod hash_hmac;
pub mod openssl_methods;
pub mod openssl;
pub mod digest_to_string;
pub mod sscanf;
pub mod rtrim_mask;
pub mod ltrim_mask;
pub mod trim_warnings;
pub mod trim_mask;
pub mod resource_to_string;
pub mod resource_type_name;
pub mod resource_write_stdout;
pub mod parse_url;

pub use itoa::{emit_itoa, emit_itoa_into};
pub use offset_warning::emit_string_offset_warning;
/// Emit integer-to-string conversion helper.
pub use concat::emit_concat;
pub use str_append::emit_str_append;
/// Emit string concatenation helper.
pub use ftoa::{emit_ftoa, emit_ftoa_repr};
pub use php_num_scan::emit_php_num_scan;
/// Emit float-to-string conversion helper.
pub use str_eq::emit_str_eq;
/// Emit case-sensitive string equality check.
pub use str_loose_eq::emit_str_loose_eq;
/// Emit PHP's `zendi_smart_strcmp` and the numeric-string classification it needs.
pub use str_smart_cmp::{emit_num_run_class, emit_str_numeric_ex, emit_str_smart_cmp};
/// Emit case-insensitive string equality check.
pub use locale_strtod::{emit_locale_strtod, emit_normalize_decimal_point};
pub use str_to_number::emit_str_to_number;
pub use numeric_value::emit_str_numeric_value;
/// Emit string-to-int parameter coercion validation helper.
pub use str_to_number::emit_str_looks_like_int_for_coercion;
/// Emit string-to-number conversion helper.
pub use str_to_int::emit_str_to_int;
pub use str_to_int_base::emit_str_to_int_base;
/// Emit PHP string-to-integer cast helper.
pub use number_format::emit_number_format;
/// Emit number formatting helper.
pub use atoi::emit_atoi;
/// Emit ASCII-to-integer conversion.
pub use strcopy::{emit_str_dup_owned, emit_strcopy};
/// Emit string copy helper.
pub use concat_scratch::emit_concat_scratch;
pub use str_new_owned::emit_str_new_owned;
/// Fixed capacity shared by emitters that prove a result fits the concat scratch buffer.
pub use concat_scratch::{FLOAT_SPILL_SLOTS, FLOAT_WINDOW_BYTES};
pub use strbuf::emit_strbuf;
/// Emit the growable output buffer used by `json_encode()` and `serialize()`.
pub use strbuf::{STRBUF_SIZE, STRBUF_WRITE};
pub use str_persist::{emit_str_persist, emit_str_zero};
/// Emit string persistence helper.
pub use str_inc_dec::{emit_mixed_inc_dec, emit_str_inc_dec};
/// Emit PHP's `++`/`--` on a string value and its boxed dispatch entry point.
pub use strtolower::emit_strtolower;
/// Emit lowercase string conversion.
pub use strtoupper::emit_strtoupper;
/// Emit uppercase string conversion.
pub use trim::emit_trim;
/// Emit trim helper (strips whitespace from both ends).
pub use ltrim::emit_ltrim;
/// Emit left trim helper.
pub use rtrim::emit_rtrim;
/// Emit right trim helper.
pub use strpos::emit_strpos;
pub use strpbrk::emit_strpbrk;
/// Emit string position lookup (first occurrence).
/// Emit the last-byte position lookup behind `strrchr()`.
pub use strrchr::emit_strrchr_pos;
pub use strrpos::emit_strrpos;
/// Emit the shared `strspn()`/`strcspn()` segment scan.
pub use strspn::emit_strspn;
/// Emit the `get_html_translation_table()` builder and name the tables it reads.
pub use html_translation_table::{emit_get_html_translation_table, html_translation_tables};
/// Emit the `http_build_query()` walker and name the texts it writes.
pub use http_build_query::{
    emit_http_build_query, http_build_query_texts,
    DEFAULT_SEPARATOR as HTTP_QUERY_DEFAULT_SEPARATOR,
};
/// Emit the `unpack()` format walker, with its diagnostics and status words.
pub use unpack::{emit_unpack, unpack_messages, UNPACK_BAD_FORMAT, UNPACK_BAD_OFFSET, UNPACK_OK};
/// Emit the `strcoll()` libc collation helper.
pub use strcoll::emit_strcoll;
/// Emit the `escapeshellarg()` / `escapeshellcmd()` helpers and their `ARG_MAX` cache.
pub use escapeshell::{emit_escapeshell, EscapeStatus, CMD_MAX_LEN_SYMBOL};
/// Emit the `metaphone()` phonetic key builder.
pub use metaphone::emit_metaphone;
/// Emit the `hebrev()` logical-to-visual converter.
pub use hebrev::{emit_hebrev, hebrev_class_table, hebrev_mirror_table};
/// Emit the stateful `strtok()` tokenizer.
pub use strtok::emit_strtok;
/// Emit the `similar_text()` matching byte counter.
pub use similar_text::emit_similar_text;
/// Emit the `version_compare()` comparison and operator helpers.
pub use version_compare::emit_version_compare;
/// Emit the `htmlspecialchars_decode()` entity decoder.
pub use htmlspecialchars_decode::emit_htmlspecialchars_decode;
/// Emit the `levenshtein()` distance helper.
pub use levenshtein::emit_levenshtein;
/// Emit the `soundex()` key builder.
pub use soundex::{emit_soundex, SOUNDEX_CODES};
/// Emit the `convert_uudecode()` decoder.
pub use uudecode::emit_convert_uudecode;
/// Emit the `convert_uuencode()` encoder.
pub use uuencode::emit_convert_uuencode;
/// Emit the seeded `str_shuffle()` Fisher-Yates walk.
pub use str_shuffle::emit_str_shuffle;
/// Emit the `str_increment()` and `str_decrement()` steppers.
pub use str_increment::emit_str_increment;
/// Emit the `stripcslashes()` and `quoted_printable_decode()` decoders.
pub use escape_decode::emit_escape_decode;
/// Emit the `utf8_encode()` and `utf8_decode()` converters.
pub use utf8_latin1::emit_utf8_latin1;
/// Emit the `substr_compare()` window validation and compare.
pub use substr_compare::emit_substr_compare;
pub use strstr_len::emit_strstr_len;
/// Emit string position lookup (last occurrence).
pub use stripos::emit_stripos;
/// Emit case-insensitive string position lookup (first occurrence).
pub use strripos::emit_strripos;
/// Emit case-insensitive string position lookup (last occurrence).
pub use str_repeat::emit_str_repeat;
/// Emit string repeat helper.
pub use strrev::emit_strrev;
pub use str_rot13::emit_str_rot13;
/// Emit string reverse helper.
pub use grapheme_strrev::emit_grapheme_strrev;
/// Emit grapheme-aware string reverse helper.
pub use chr::emit_chr;
/// Emit character code to string helper.
pub use strcmp::emit_strcmp;
/// Emit case-sensitive string comparison.
pub use strcasecmp::emit_strcasecmp;
/// Emit PHP natural-order string comparison.
pub use strnatcmp::emit_strnatcmp;
/// Emit length-limited case-sensitive string comparison.
pub use strncmp::emit_strncmp;
/// Emit length-limited case-insensitive string comparison.
pub use strncasecmp::emit_strncasecmp;
/// Emit case-insensitive string comparison.
pub use str_starts_with::emit_str_starts_with;
/// Emit check for string prefix match.
pub use str_ends_with::emit_str_ends_with;
/// Emit check for string suffix match.
pub use str_replace::emit_str_replace;
/// Emit string replace helper.
pub use explode::emit_explode;
/// Emit explode (split by delimiter) helper.
pub use implode::emit_implode;
/// Emit implode (join array to string) helper.
pub use implode_int::emit_implode_int;
/// Emit integer-optimized implode helper.
pub use implode_bool::emit_implode_bool;
/// Emit bool-element implode helper (`true` → `"1"`, `false` → `""`).
pub use implode_float::emit_implode_float;
/// Emit float-element implode helper (each element in PHP's `precision = 14` text).
pub use ucwords::emit_ucwords;
/// Emit uppercase-words helper.
pub use str_ireplace::emit_str_ireplace;
/// Emit case-insensitive string replace.
pub use substr_count::emit_substr_count;
/// Emit the non-overlapping substring occurrence counter.
pub use substr_replace::emit_substr_replace;
/// Emit the string offset write helper behind `$s[$i] = $v`.
pub use str_offset_set::emit_str_offset_set;
/// Emit substring replace helper.
pub use str_pad::emit_str_pad;
/// Emit string padding helper.
pub use str_split::emit_str_split;
pub use str_split_count::emit_str_split_count;
/// Emit string to array split helper.
pub use addslashes::emit_addslashes;
/// Emit addcslashes escaping helper.
pub use addcslashes::emit_addcslashes;
/// Character-list diagnostics shared with the fixed data section.
pub use addcslashes::{
    ADDCSLASHES_INCREMENT_WARNING, ADDCSLASHES_LEFT_WARNING, ADDCSLASHES_PLAIN_WARNING,
    ADDCSLASHES_RIGHT_WARNING,
};
/// Emit addslashes escaping helper.
pub use stripslashes::emit_stripslashes;
/// Emit stripslashes unescaping helper.
pub use nl2br::emit_nl2br;
/// Emit the base_convert numeral re-renderer.
pub use base_convert::emit_base_convert;
/// Emit the chunk_split fixed-length splitter.
pub use chunk_split::emit_chunk_split;
pub use chunk_split_len::emit_chunk_split_len;
/// Emit the count_chars byte-frequency tally.
pub use count_chars::emit_count_chars;
pub use count_chars_distinct::emit_count_chars_distinct;
/// Emit the strtr pairwise and replacement-pair translators.
pub use strtr::emit_strtr;
/// Emit the quotemeta regular-expression metacharacter escaper.
pub use quotemeta::emit_quotemeta;
/// Emit the quoted_printable_encode MIME transfer encoder.
pub use quoted_printable_encode::emit_quoted_printable_encode;
/// Emit the str_word_count word scanner.
pub use str_word_count::emit_str_word_count;
/// Emit newline to `<br>` conversion.
pub use wordwrap::emit_wordwrap;
/// Emit wordwrap helper.
pub use bin2hex::emit_bin2hex;
pub use bin2hex_len::emit_bin2hex_len;
/// Emit the shared unsigned integer-to-base renderer used by dechex/decbin/decoct.
pub use dec_to_base::emit_dec_to_base;
/// Emit the shared base-digit parser used by hexdec/bindec/octdec.
pub use base_to_number::emit_base_to_number;
/// Emit binary-to-hexadecimal encoding.
pub use hex2bin::emit_hex2bin;
/// Emit hexadecimal-to-binary decoding.
pub use inet_ntop::emit_inet_ntop;
/// Emit inet_ntop (network address to string) conversion.
pub use inet_pton::emit_inet_pton;
/// Emit inet_pton (string to network address) conversion.
pub use ip2long::emit_ip2long;
/// Emit IP-to-long address conversion.
pub use long2ip::emit_long2ip;
/// Emit long-to-IP address conversion.
pub use htmlspecialchars::emit_htmlspecialchars;
/// Emit HTML special characters escaping.
pub use html_entity_decode::emit_html_entity_decode;
/// Emit PHP `strip_tags()` helper.
pub use strip_tags::{emit_strip_tags, emit_strip_tags_count};
/// Emit HTML entity decode helper.
pub use urlencode::emit_urlencode;
/// Emit URL encoding helper.
pub use urldecode::emit_urldecode;
/// Emit URL decoding helper.
pub use rawurlencode::emit_rawurlencode;
/// Emit raw URL encoding helper.
pub use base64_encode::emit_base64_encode;
/// Emit Base64 encoding helper.
pub use base64_decode::emit_base64_decode;
pub use base64_decode_len::emit_base64_decoded_len;
/// Emit Base64 decoding helper.
/// Re-export the php-src reverse-table sentinels so `runtime::data::fixed` builds
/// `_b64_decode_tbl` from the exact classification `__rt_base64_decode` reads back.
pub use base64_decode::{B64_DECODE_INVALID, B64_DECODE_SKIP, B64_DECODE_WHITESPACE};
pub use sprintf::emit_sprintf;
pub use sprintf_mixed_cast::emit_sprintf_mixed_casts;
pub use sprintf_pack_mixed::emit_sprintf_pack_mixed;
pub use vsprintf::emit_vsprintf;
/// Emit sprintf formatting helper.
pub use md5::emit_md5;
/// Emit MD5 hash helper.
pub use sha1::emit_sha1;
/// Emit CRC-32 checksum helper.
pub use crc32::{emit_crc32, CRC32_TABLE, CRC32_TABLE8};
/// Emits the optional shared mbstring bridge result adapters.
pub use iconv::emit_iconv;
pub use mbstring::{emit_mb_case_utf8, emit_mb_strlen_utf8, emit_mbstring};
pub use mbstring::{mb_case_tables, MB_STRIPOS_BAD_OFFSET};
/// Emit SHA1 hash helper.
pub use hash::emit_hash;
/// Emit generic hash helper.
pub use hash_hmac::emit_hash_hmac;
pub use openssl_methods::emit_openssl_methods;
pub use openssl::emit_openssl_cipher;
/// Emit keyed-hash HMAC helper.
pub use hash_algos::emit_hash_algos_list;
pub use hash_context::emit_hash_context;
/// Emit the incremental HashContext helpers (hash_init/update/final/copy).
/// Emit the supported-hash-algorithm-name list helper.
pub use hash_equals::emit_hash_equals;
/// Emit timing-safe string-equality helper.
pub use digest_to_string::emit_digest_to_string;
/// Emit the shared raw-digest-to-PHP-string formatter used by hash/md5/sha1.
pub use sscanf::emit_sscanf;
/// Emit string scanf parsing helper.
pub use rtrim_mask::emit_rtrim_mask;
/// Emit right trim with custom mask helper.
pub use ltrim_mask::emit_ltrim_mask;
/// Emit left trim with custom mask helper.
pub use trim_mask::emit_trim_mask;
/// Emit trim with custom mask helper.
pub use resource_to_string::emit_resource_to_string;
/// Emit resource-to-string conversion.
pub use resource_type_name::{emit_resource_type_name, PROCESS_RESOURCE_KIND};
/// Emit the resource type-name resolver (`stream` when open, `Unknown` once closed).
pub use resource_write_stdout::emit_resource_write_stdout;
/// Emit the PHP-compatible URL component scanner.
pub use parse_url::emit_parse_url;

pub use html_entity_decode::DOCTYPE_UNSUPPORTED_MSG;

//! Purpose:
//! Coordinates emission of all runtime helper labels for supported targets.
//! Orders core, managed-value, and platform-facing helper groups so dependencies are available.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emit_runtime()`.
//!
//! Key details:
//! - Emission order is part of the runtime contract because helpers branch to labels and data symbols emitted elsewhere.

mod managed;
mod platform;

use super::{
    bcmath, callables, curl, diagnostics, exceptions, generators, numeric, round_mode,
    strings, system,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::RuntimeFeatures;

/// Emits all runtime helper labels in dependency order for supported targets.
///
/// Emits core helpers first, followed by managed-value helpers and platform-facing helpers.
/// Each category is emitted before any code that depends on it, ensuring labels
/// are available when branches are assembled.
pub(crate) fn emit_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    diagnostics::emit_diagnostics(emitter, features);
    // The filter bridge is linked by any program that injects its prelude, and by the
    // eval bridge's dynamic catalog. Emit the stubs in both cases; `filter_regex` only
    // tail-calls PCRE2 when the regex feature is selected.
    if features.filter || features.eval_bridge {
        super::filter_regex::emit_filter_regex(emitter, features);
    }

    // Shared numeric coercions. Emitted first because string, array, and cast helpers all
    // branch into `__rt_php_float_to_int` for PHP's float→int rules.
    numeric::emit_php_float_to_int(emitter);
    numeric::emit_php_float_to_int_cap(emitter);
    numeric::emit_abs_int(emitter);
    numeric::emit_sqrt_add_int(emitter);
    numeric::emit_sqrt_sum_range(emitter);
    round_mode::emit_round_mode(emitter);

    // String runtime functions
    strings::emit_concat_scratch(emitter);
    strings::emit_str_new_owned(emitter);
    strings::emit_strbuf(emitter);
    strings::emit_itoa(emitter);
    strings::emit_string_offset_warning(emitter);
    strings::emit_itoa_into(emitter);
    strings::emit_resource_to_string(emitter);
    strings::emit_resource_type_name(emitter, features.pgsql_legacy_resources);
    strings::emit_resource_debug_type_name(emitter);
    strings::emit_resource_write_stdout(emitter);
    strings::emit_php_num_scan(emitter);
    strings::emit_ftoa(emitter);
    strings::emit_ftoa_repr(emitter);
    strings::emit_concat(emitter);
    strings::emit_str_append(emitter, features.mbstring || features.eval_bridge);
    strings::emit_str_bitwise(emitter);
    strings::emit_str_set_offset(emitter);
    strings::emit_atoi(emitter);
    strings::emit_str_eq(emitter);
    strings::emit_locale_strtod(emitter);
    strings::emit_normalize_decimal_point(emitter);
    strings::emit_str_to_number(emitter);
    strings::emit_str_numeric_value(emitter);
    strings::emit_str_looks_like_int_for_coercion(emitter);
    strings::emit_str_to_int(emitter);
    strings::emit_str_to_int_base(emitter);
    strings::emit_num_run_class(emitter);
    strings::emit_str_numeric_ex(emitter);
    strings::emit_str_smart_cmp(emitter);
    strings::emit_str_loose_eq(emitter);
    strings::emit_number_format(emitter);
    strings::emit_strcopy(emitter);
    strings::emit_str_dup_owned(emitter);
    strings::emit_str_persist(emitter, features.mbstring || features.eval_bridge);
    if features.sodium {
        strings::emit_str_zero(emitter);
    }
    strings::emit_str_persist_owned(emitter);
    strings::emit_str_inc_dec(emitter);
    strings::emit_mixed_inc_dec(emitter);
    strings::emit_mixed_add_int(emitter);
    strings::emit_strtolower(emitter, features.mbstring || features.eval_bridge);
    strings::emit_strtoupper(emitter, features.mbstring || features.eval_bridge);
    strings::emit_trim(emitter);
    strings::emit_ltrim(emitter);
    strings::emit_rtrim(emitter);
    strings::emit_strpos(emitter);
    strings::emit_strpbrk(emitter);
    strings::emit_strrpos(emitter);
    strings::emit_strrchr_pos(emitter);
    strings::emit_unpack(emitter);
    strings::emit_http_build_query(emitter);
    strings::emit_get_html_translation_table(emitter);
    strings::emit_strcoll(emitter);
    strings::emit_escapeshell(emitter);
    strings::emit_metaphone(emitter);
    strings::emit_hebrev(emitter);
    strings::emit_strtok(emitter);
    strings::emit_similar_text(emitter);
    strings::emit_version_compare(emitter);
    strings::emit_htmlspecialchars_decode(emitter);
    strings::emit_levenshtein(emitter);
    strings::emit_soundex(emitter);
    strings::emit_convert_uudecode(emitter);
    strings::emit_convert_uuencode(emitter);
    strings::emit_str_shuffle(emitter);
    strings::emit_str_increment(emitter);
    strings::emit_escape_decode(emitter);
    strings::emit_utf8_latin1(emitter);
    strings::emit_strstr_len(emitter);
    strings::emit_stripos(emitter);
    strings::emit_strripos(emitter);
    strings::emit_strcspn(emitter);
    strings::emit_strspn(emitter);
    strings::emit_str_repeat(emitter);
    strings::emit_strrev(emitter);
    strings::emit_str_rot13(emitter);
    strings::emit_grapheme_strrev(emitter);
    strings::emit_chr(emitter);
    strings::emit_strcmp(emitter);
    strings::emit_strcasecmp(emitter);
    strings::emit_name_list_find_ci(emitter);
    strings::emit_name_list_entry(emitter);
    strings::emit_strnatcmp(emitter);
    strings::emit_strncmp(emitter);
    strings::emit_strncasecmp(emitter);
    strings::emit_str_starts_with(emitter);
    strings::emit_str_ends_with(emitter);
    strings::emit_str_replace(emitter);
    strings::emit_str_replace_array(emitter);
    strings::emit_explode(emitter);
    strings::emit_implode(emitter);
    strings::emit_implode_int(emitter);
    strings::emit_implode_bool(emitter);
    strings::emit_implode_float(emitter);
    strings::emit_ucwords(emitter);
    strings::emit_str_ireplace(emitter);
    strings::emit_substr_replace(emitter);
    strings::emit_str_offset_set(emitter);
    strings::emit_substr_count(emitter);
    strings::emit_substr_compare(emitter);
    strings::emit_str_pad(emitter);
    strings::emit_str_split(emitter);
    strings::emit_str_split_count(emitter);
    strings::emit_addslashes(emitter);
    if features.addcslashes || features.descriptor_invoker || features.eval_bridge {
        strings::emit_addcslashes(emitter);
    }
    strings::emit_stripslashes(emitter);
    strings::emit_nl2br(emitter);
    strings::emit_chunk_split(emitter);
    strings::emit_preg_quote(emitter);
    strings::emit_chunk_split_len(emitter);
    strings::emit_quotemeta(emitter);
    strings::emit_quoted_printable_encode(emitter);
    strings::emit_str_word_count(emitter);
    strings::emit_count_chars(emitter);
    strings::emit_count_chars_distinct(emitter);
    strings::emit_strtr(emitter);
    strings::emit_wordwrap(emitter);
    strings::emit_bin2hex(emitter);
    strings::emit_bin2hex_len(emitter);
    strings::emit_dec_to_base(emitter);
    strings::emit_base_to_number(emitter);
    strings::emit_base_convert(emitter);
    strings::emit_long2ip(emitter);
    strings::emit_ip2long(emitter);
    strings::emit_inet_ntop(emitter);
    strings::emit_inet_pton(emitter);
    strings::emit_hex2bin(emitter);
    strings::emit_htmlspecialchars(emitter);
    strings::emit_html_entity_decode(emitter);
    strings::emit_strip_tags(emitter);
    strings::emit_strip_tags_count(emitter);
    strings::emit_urlencode(emitter);
    strings::emit_urldecode(emitter);
    strings::emit_rawurlencode(emitter);
    strings::emit_parse_url(emitter);
    strings::emit_md5(emitter);
    strings::emit_sha1(emitter);
    strings::emit_crc32(emitter);
    strings::ctype::emit_ctype(emitter);
    // Always present: native UTF-8 `mb_check_encoding()` calls use it without the bridge.
    strings::emit_mb_strlen_utf8(emitter);
    if features.mbstring || features.eval_bridge {
        strings::emit_mbstring(emitter, features.eval_bridge, features.mbregex);
    }
    if features.mb_case {
        strings::emit_mb_case_utf8(emitter);
    }
    strings::emit_iconv(emitter);
    strings::emit_hash(emitter);
    strings::emit_hash_hmac(emitter);
    strings::emit_hash_equals(emitter);
    strings::emit_hash_algos_list(emitter);
    strings::emit_hash_context(emitter);

    // ext/curl easy-handle helpers. Emitted unconditionally, like the hash-context
    // family: each one reaches the bridge through a null-by-default function-pointer
    // slot, so a program that never uses curl carries a few hundred unreachable bytes
    // and NO reference to any `elephc_curl_*` symbol.
    curl::emit_curl(emitter);
    strings::emit_openssl_methods(emitter);
    strings::emit_openssl_cipher(emitter);
    strings::emit_sodium_box(emitter);
    strings::emit_digest_to_string(emitter);
    strings::emit_base64_encode(emitter);
    strings::emit_base64_decode(emitter);
    strings::emit_base64_decoded_len(emitter);
    strings::emit_sprintf(emitter);
    strings::emit_sprintf_pack_mixed(emitter);
    strings::emit_sprintf_mixed_casts(emitter, features.eval_bridge);
    strings::emit_vsprintf(emitter);
    strings::emit_sscanf(emitter);
    strings::emit_rtrim_mask(emitter);
    strings::emit_ltrim_mask(emitter);
    strings::emit_trim_mask(emitter);
    bcmath::emit_bcmath(emitter);

    // Callable introspection runtime functions
    callables::emit_is_callable_runtime(emitter);
    callables::emit_function_exists_lookup(emitter);
    callables::emit_callable_descriptor_release(emitter);
    callables::emit_callable_descriptor_method_name(emitter);
    callables::emit_callable_param_is_by_ref(emitter);
    callables::emit_mixed_spread_array(emitter);
    callables::emit_invoker_ref_cell_to_mixed(emitter);
    callables::emit_invoker_borrowed_ref_marker(emitter);
    callables::emit_callable_lookup(emitter);
    callables::emit_callable_invoke_owned_args(emitter);
    callables::emit_throw_named_parameter_overwrite(emitter);
    callables::emit_throw_unknown_named_parameter(emitter);
    callables::emit_throw_positional_after_named(emitter);
    callables::emit_invoker_param_name_index(emitter);
    callables::emit_invoker_lookup_param(emitter);
    callables::emit_closure_bind(emitter);
    callables::emit_closure_set_scope(emitter);
    callables::emit_callable_closure_copy(emitter);
    callables::emit_callable_closure_from_owned(emitter);

    // System runtime functions
    system::emit_build_argv(emitter);
    system::emit_time(emitter);
    system::emit_microtime(emitter);
    system::emit_microtime_build_into(emitter);
    system::emit_microtime_str(emitter);
    system::emit_microtime_mixed(emitter);
    system::emit_php_uname(emitter);
    system::emit_php_binary(emitter);
    super::objects::emit_weak_reference(emitter);
    super::objects::emit_weak_map(emitter);
    system::emit_getenv(emitter);
    system::emit_getenv_all(emitter);
    system::emit_error_log(emitter);

    system::emit_shell_exec(emitter, features.web);
    system::emit_startup_locale(emitter);
    system::emit_date(emitter);
    system::emit_date_default_timezone(emitter);
    system::emit_checkdate(emitter);
    system::emit_getdate(emitter);
    system::emit_last_error(emitter);
    system::emit_getopt(emitter);
    system::emit_ini_config(emitter);
    system::emit_time_limit(emitter);
    system::emit_assertions(emitter);
    system::emit_shutdown_functions(emitter);
    system::emit_tick_functions(emitter);
    system::emit_localtime(emitter);
    system::emit_hrtime(emitter);
    system::emit_mktime(emitter);
    system::emit_strtotime(emitter);
    system::emit_pcntl_rusage_array(emitter);
    system::emit_pcntl_siginfo_array(emitter);
    system::emit_pcntl_signal_dispatch(emitter);
    system::emit_json_encode_bool(emitter);
    system::emit_json_encode_null(emitter);
    system::emit_json_encode_str(emitter);
    system::emit_json_encode_mixed(emitter, features.eval_bridge);
    system::emit_json_encode_float(emitter);
    system::emit_json_ftoa(emitter);
    system::emit_json_encode_object(emitter, features.eval_bridge);
    system::emit_json_pretty_helpers(emitter);
    system::emit_json_throw_error(emitter);
    system::emit_json_recursion_helpers(emitter);
    system::emit_json_depth_enter(emitter);
    system::emit_json_depth_exit(emitter);
    system::emit_json_integer_tree(emitter);
    system::emit_json_encode_array_dynamic(emitter);
    system::emit_json_encode_array_int(emitter);
    system::emit_json_encode_array_str(emitter);
    system::emit_json_encode_assoc(emitter);
    system::emit_json_decode(emitter);
    system::emit_json_decode_mixed(emitter);
    system::emit_json_last_error_msg(emitter);
    system::emit_preg_last_error_msg(emitter);
    system::emit_json_validate(emitter);
    system::emit_json_decode_count(emitter);
    system::emit_serialize(emitter);
    system::emit_unpack_integer_sequence(emitter);
    system::emit_unserialize(emitter);
    if features.regex {
        system::emit_preg_exec_wrapper(emitter);
        system::emit_preg_strip(emitter);
        system::emit_pcre_to_posix(emitter);
        system::emit_pcre2_exec_at(emitter);
        system::emit_preg_compile_warning(emitter);
        system::emit_preg_match(emitter);
        system::emit_preg_match_all(emitter);
        system::emit_preg_replace(emitter);
        system::emit_preg_replace_callback(emitter);
        system::emit_preg_split(emitter);
        system::emit_preg_compiled(emitter);
    }
    system::emit_match_unhandled(emitter);
    system::emit_stack_limit_init(emitter);
    system::emit_stack_overflow(emitter);
    // Reflection shell methods always reference the shared sorted-name search.
    system::emit_rt_sorted_name_search(emitter);
    if features.const_introspection {
        system::emit_rt_defined(emitter);
        system::emit_rt_enum_exists(emitter);
        system::emit_rt_constant(emitter);
    }
    if features.class_introspection {
        system::emit_rt_class_exists(emitter);
        system::emit_rt_trait_exists(emitter);
    }
    // The eval bridge forwards interface_exists() to the shared runtime
    // helper so request-local interface declarations participate in lookup.
    // A program can use that bridge without statically requiring class
    // introspection, so the helper must follow either capability.
    if features.class_introspection || features.eval_bridge {
        system::emit_rt_interface_exists(emitter);
    }
    if features.class_relation_introspection {
        system::emit_rt_class_relation_probe(emitter);
        system::emit_rt_class_relation_lookup(emitter);
        system::emit_rt_hash_from_name_list(emitter);
    }
    if features.class_methods_introspection {
        system::emit_rt_class_method_names(emitter);
        system::emit_rt_member_exists(emitter);
    }

    // Exception runtime functions
    exceptions::emit_exception_cleanup_frames(emitter);
    exceptions::emit_class_implements_interface(emitter);
    exceptions::emit_dynamic_instanceof(emitter);
    exceptions::emit_class_name_is_a(emitter);
    exceptions::emit_exception_matches(emitter);
    exceptions::emit_location(emitter);
    exceptions::emit_report_uncaught_exception(emitter);
    exceptions::emit_memory_fatal_report(emitter);
    exceptions::emit_fatal_route(emitter);
    exceptions::emit_throw_current_for(emitter, features.web);
    exceptions::emit_rethrow_current(emitter);
    exceptions::emit_throwable_capture_trace(emitter);
    exceptions::emit_throwable_previous(emitter);
    exceptions::emit_throwable_initialize(emitter);
    exceptions::emit_exception_chain(emitter);
    exceptions::emit_cleanup_invoke(emitter);
    exceptions::emit_cleanup_preserve_exception(emitter);
    exceptions::emit_release_slot_run(emitter);
    exceptions::emit_release_slot_table(emitter);
    exceptions::emit_release_slot_table_preserving(emitter);
    exceptions::emit_retire_slot(emitter);
    exceptions::emit_php_frame_publish(emitter);
    exceptions::emit_cleanup_call_operand_owner(emitter);
    exceptions::emit_call_operand_records(emitter);
    exceptions::emit_local_ref_cell_release(emitter);
    exceptions::emit_throwable_boxed_owners(emitter);
    exceptions::emit_destructor_throw(emitter);

    // Generator runtime helpers for Iterator methods, send/throw, and return-value retrieval.
    generators::emit_generator_runtime(emitter);

    managed::emit_managed_runtime(emitter, features);
    platform::emit_platform_runtime(emitter, features);
}

#[cfg(test)]
mod tests;

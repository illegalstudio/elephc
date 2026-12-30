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

/// Lowers a target owned by bounded dispatch group 11, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::ClassAttributeNames => Some({
            crate::lower_inst::builtins::attributes::lower_class_attribute_names(ctx, inst)
        }),
        RuntimeFnId::ClassGetAttributes => Some({
            crate::lower_inst::builtins::attributes::lower_class_get_attributes(ctx, inst)
        }),
        RuntimeFnId::Date => Some({
            crate::lower_inst::builtins::system::lower_date(ctx, inst)
        }),
        RuntimeFnId::DateDefaultTimezoneGet => Some({
            crate::lower_inst::builtins::system::lower_date_default_timezone_get(ctx, inst)
        }),
        RuntimeFnId::DateDefaultTimezoneSet => Some({
            crate::lower_inst::builtins::system::lower_date_default_timezone_set(ctx, inst)
        }),
        RuntimeFnId::Define => Some({
            crate::lower_inst::builtins::lower_define(ctx, inst)
        }),
        RuntimeFnId::Defined => Some({
            crate::lower_inst::builtins::lower_defined(ctx, inst)
        }),
        RuntimeFnId::Exec => Some({
            crate::lower_inst::builtins::system::lower_exec(ctx, inst)
        }),
        RuntimeFnId::ExtensionLoaded => Some({
            crate::lower_inst::builtins::lower_extension_loaded(ctx, inst)
        }),
        RuntimeFnId::Getdate => Some({
            crate::lower_inst::builtins::system::lower_getdate(ctx, inst)
        }),
        RuntimeFnId::Getenv => Some({
            crate::lower_inst::builtins::system::lower_getenv(ctx, inst)
        }),
        RuntimeFnId::Dl => Some({
            crate::lower_inst::builtins::system::lower_dl(ctx, inst)
        }),
        RuntimeFnId::ErrorClearLast => Some({
            crate::lower_inst::builtins::system::lower_error_clear_last(ctx, inst)
        }),
        RuntimeFnId::ErrorGetLast => Some({
            crate::lower_inst::builtins::system::lower_error_get_last(ctx, inst)
        }),
        RuntimeFnId::Getopt => Some({
            crate::lower_inst::builtins::getopt::lower_getopt(ctx, inst)
        }),
        RuntimeFnId::GetoptRestIndex => Some({
            crate::lower_inst::builtins::getopt::lower_getopt_rest_index(ctx, inst)
        }),
        RuntimeFnId::GetCfgVar => Some({
            crate::lower_inst::builtins::ini_config::lower_get_cfg_var(ctx, inst)
        }),
        RuntimeFnId::GetIncludePath => Some({
            crate::lower_inst::builtins::ini_config::lower_get_include_path(ctx, inst)
        }),
        RuntimeFnId::IniParseQuantity => Some({
            crate::lower_inst::builtins::ini_config::lower_ini_parse_quantity(ctx, inst)
        }),
        RuntimeFnId::ParseIniFile => Some({
            crate::lower_inst::builtins::parse_ini::lower_parse_ini_file(ctx, inst)
        }),
        RuntimeFnId::ParseIniString => Some({
            crate::lower_inst::builtins::parse_ini::lower_parse_ini_string(ctx, inst)
        }),
        RuntimeFnId::PhpIniLoadedFile => Some({
            crate::lower_inst::builtins::ini_config::lower_php_ini_loaded_file(ctx, inst)
        }),
        RuntimeFnId::PhpIniScannedFiles => Some({
            crate::lower_inst::builtins::ini_config::lower_php_ini_scanned_files(ctx, inst)
        }),
        RuntimeFnId::ElephcIniSetIncludePath => Some({
            crate::lower_inst::builtins::ini_config::lower_ini_set_include_path(ctx, inst)
        }),
        RuntimeFnId::SetIncludePath => Some({
            crate::lower_inst::builtins::ini_config::lower_set_include_path(ctx, inst)
        }),
        RuntimeFnId::SetTimeLimit => Some({
            crate::lower_inst::builtins::time_limit::lower_set_time_limit(ctx, inst)
        }),
        RuntimeFnId::ElephcIniTimeLimitGet => Some({
            crate::lower_inst::builtins::time_limit::lower_ini_time_limit_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniTimeLimitSet => Some({
            crate::lower_inst::builtins::time_limit::lower_ini_time_limit_set(ctx, inst)
        }),
        RuntimeFnId::Assert => Some({
            crate::lower_inst::builtins::assert::lower_assert(ctx, inst)
        }),
        RuntimeFnId::AssertOptions => Some({
            crate::lower_inst::builtins::assert::lower_assert_options(ctx, inst)
        }),
        RuntimeFnId::ElephcAssertionsEnabled => Some({
            crate::lower_inst::builtins::assert::lower_assertions_enabled(ctx, inst)
        }),
        RuntimeFnId::ElephcIniAssertGet => Some({
            crate::lower_inst::builtins::assert::lower_ini_assert_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniAssertSet => Some({
            crate::lower_inst::builtins::assert::lower_ini_assert_set(ctx, inst)
        }),
        RuntimeFnId::ElephcIniHighlightGet => Some({
            crate::lower_inst::builtins::highlight::lower_ini_highlight_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniHighlightSet => Some({
            crate::lower_inst::builtins::highlight::lower_ini_highlight_set(ctx, inst)
        }),
        RuntimeFnId::HighlightString => Some({
            crate::lower_inst::builtins::highlight::lower_highlight(ctx, inst, elephc_codegen_support::runtime::KIND_SOURCE)
        }),
        RuntimeFnId::HighlightFile => Some({
            crate::lower_inst::builtins::highlight::lower_highlight(ctx, inst, elephc_codegen_support::runtime::KIND_FILE)
        }),
        RuntimeFnId::ShowSource => Some({
            crate::lower_inst::builtins::highlight::lower_highlight(ctx, inst, elephc_codegen_support::runtime::KIND_SHOW)
        }),
        RuntimeFnId::PhpStripWhitespace => Some({
            crate::lower_inst::builtins::highlight::lower_highlight(ctx, inst, elephc_codegen_support::runtime::KIND_STRIP)
        }),
        RuntimeFnId::Getmypid => Some({
            crate::lower_inst::builtins::system::lower_getmypid(ctx, inst)
        }),
        RuntimeFnId::Gmdate => Some({
            crate::lower_inst::builtins::system::lower_gmdate(ctx, inst)
        }),
        RuntimeFnId::Gmmktime => Some({
            crate::lower_inst::builtins::system::lower_gmmktime(ctx, inst)
        }),
        RuntimeFnId::Header => Some({
            crate::lower_inst::builtins::system::lower_header(ctx, inst)
        }),
        RuntimeFnId::Hrtime => Some({
            crate::lower_inst::builtins::system::lower_hrtime(ctx, inst)
        }),
        RuntimeFnId::HttpResponseCode => Some({
            crate::lower_inst::builtins::system::lower_http_response_code(ctx, inst)
        }),
        RuntimeFnId::JsonDecode => Some({
            crate::lower_inst::builtins::json::lower_json_decode(ctx, inst)
        }),
        RuntimeFnId::JsonDecodeCount => Some({
            crate::lower_inst::builtins::json::lower_json_decode_count(ctx, inst)
        }),
        RuntimeFnId::JsonEncode => Some({
            crate::lower_inst::builtins::json::lower_json_encode(ctx, inst)
        }),
        RuntimeFnId::JsonEncodeStr => Some({
            crate::lower_inst::builtins::json::lower_json_encode_str(ctx, inst)
        }),
        RuntimeFnId::JsonLastError => Some({
            crate::lower_inst::builtins::json::lower_json_last_error(ctx, inst)
        }),
        RuntimeFnId::JsonLastErrorMsg => Some({
            crate::lower_inst::builtins::json::lower_json_last_error_msg(ctx, inst)
        }),
        RuntimeFnId::JsonValidate => Some({
            crate::lower_inst::builtins::json::lower_json_validate(ctx, inst)
        }),
        RuntimeFnId::Localtime => Some({
            crate::lower_inst::builtins::system::lower_localtime(ctx, inst)
        }),
        RuntimeFnId::MemoryGetAllocations
        | RuntimeFnId::MemoryGetFrees
        | RuntimeFnId::MemoryGetPeakUsage
        | RuntimeFnId::MemoryGetUsage
        | RuntimeFnId::MemoryResetPeakUsage
        => Some(crate::lower_inst::builtins::memory::lower(ctx, inst, target)),
        RuntimeFnId::ElephcSetDisplayErrors => Some({
            crate::lower_inst::builtins::memory::lower_set_display_errors(ctx, inst)
        }),
        RuntimeFnId::ElephcSetMemoryLimit => Some({
            crate::lower_inst::builtins::memory::lower_set_memory_limit(ctx, inst)
        }),
        RuntimeFnId::Microtime => Some({
            crate::lower_inst::builtins::system::lower_microtime(ctx, inst)
        }),
        RuntimeFnId::Mktime => Some({
            crate::lower_inst::builtins::system::lower_mktime(ctx, inst)
        }),
        RuntimeFnId::Passthru => Some({
            crate::lower_inst::builtins::system::lower_passthru(ctx, inst)
        }),
        RuntimeFnId::PhpUname => Some({
            crate::lower_inst::builtins::system::lower_php_uname(ctx, inst)
        }),
        RuntimeFnId::Phpversion => Some({
            crate::lower_inst::builtins::lower_phpversion(ctx, inst)
        }),
        RuntimeFnId::PregLastError => Some({
            crate::lower_inst::builtins::regex_errors::lower_preg_last_error(ctx, inst)
        }),
        RuntimeFnId::PregLastErrorMsg => Some({
            crate::lower_inst::builtins::regex_errors::lower_preg_last_error_msg(ctx, inst)
        }),
        RuntimeFnId::PregMatch => Some({
            crate::lower_inst::builtins::regex::lower_preg_match(ctx, inst)
        }),
        RuntimeFnId::PregMatchAll => Some({
            crate::lower_inst::builtins::regex::lower_preg_match_all(ctx, inst)
        }),
        RuntimeFnId::PregReplace => Some({
            crate::lower_inst::builtins::regex::lower_preg_replace(ctx, inst)
        }),
        RuntimeFnId::PregSplit => Some({
            crate::lower_inst::builtins::regex::lower_preg_split(ctx, inst)
        }),
        RuntimeFnId::PregCompile => Some({
            crate::lower_inst::builtins::regex_compiled::lower_preg_compile(ctx, inst)
        }),
        RuntimeFnId::PregFree => Some({
            crate::lower_inst::builtins::regex_compiled::lower_preg_free(ctx, inst)
        }),
        RuntimeFnId::PregMatchCompiled => Some({
            crate::lower_inst::builtins::regex_compiled::lower_preg_match_compiled(ctx, inst)
        }),
        RuntimeFnId::Putenv => Some({
            crate::lower_inst::builtins::system::lower_putenv(ctx, inst)
        }),
        RuntimeFnId::Serialize => Some({
            crate::lower_inst::builtins::serialize::lower_serialize(ctx, inst)
        }),
        RuntimeFnId::ShellExec => Some({
            crate::lower_inst::builtins::system::lower_shell_exec(ctx, inst)
        }),
        RuntimeFnId::Sleep => Some({
            crate::lower_inst::builtins::system::lower_sleep(ctx, inst)
        }),
        RuntimeFnId::Strtotime => Some({
            crate::lower_inst::builtins::system::lower_strtotime(ctx, inst)
        }),
        _ => None,
    }
}

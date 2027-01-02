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

/// Lowers a target owned by bounded dispatch group 11, or returns `None`.
pub(super) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::ClassAttributeNames => Some({
            crate::codegen::lower_inst::builtins::attributes::lower_class_attribute_names(ctx, inst)
        }),
        RuntimeFnId::ClassGetAttributes => Some({
            crate::codegen::lower_inst::builtins::attributes::lower_class_get_attributes(ctx, inst)
        }),
        RuntimeFnId::Date => Some({
            crate::codegen::lower_inst::builtins::system::lower_date(ctx, inst)
        }),
        RuntimeFnId::DateDefaultTimezoneGet => Some({
            crate::codegen::lower_inst::builtins::system::lower_date_default_timezone_get(ctx, inst)
        }),
        RuntimeFnId::DateDefaultTimezoneSet => Some({
            crate::codegen::lower_inst::builtins::system::lower_date_default_timezone_set(ctx, inst)
        }),
        RuntimeFnId::Define => Some({
            crate::codegen::lower_inst::builtins::lower_define(ctx, inst)
        }),
        RuntimeFnId::Defined => Some({
            crate::codegen::lower_inst::builtins::lower_defined(ctx, inst)
        }),
        RuntimeFnId::Exec => Some({
            crate::codegen::lower_inst::builtins::exec::lower_exec(ctx, inst)
        }),
        RuntimeFnId::ExecOutputInit => Some({
            crate::codegen::lower_inst::builtins::exec::lower_exec_output_init(ctx, inst)
        }),
        RuntimeFnId::ExecOutput => Some({
            crate::codegen::lower_inst::builtins::exec::lower_exec_output(ctx, inst)
        }),
        RuntimeFnId::ExecStatus => Some({
            crate::codegen::lower_inst::builtins::exec::lower_exec_status(ctx, inst)
        }),
        RuntimeFnId::ExtensionLoaded => Some({
            crate::codegen::lower_inst::builtins::lower_extension_loaded(ctx, inst)
        }),
        RuntimeFnId::Getdate => Some({
            crate::codegen::lower_inst::builtins::system::lower_getdate(ctx, inst)
        }),
        RuntimeFnId::Getenv => Some({
            crate::codegen::lower_inst::builtins::system::lower_getenv(ctx, inst)
        }),
        RuntimeFnId::Dl => Some({
            crate::codegen::lower_inst::builtins::system::lower_dl(ctx, inst)
        }),
        RuntimeFnId::ErrorClearLast => Some({
            crate::codegen::lower_inst::builtins::system::lower_error_clear_last(ctx, inst)
        }),
        RuntimeFnId::ErrorGetLast => Some({
            crate::codegen::lower_inst::builtins::system::lower_error_get_last(ctx, inst)
        }),
        RuntimeFnId::Getopt => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt(ctx, inst)
        }),
        RuntimeFnId::GetoptRestIndex => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt_rest_index(ctx, inst)
        }),
        RuntimeFnId::GetoptLongOptionsGuard => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt_long_options_guard(ctx, inst)
        }),
        RuntimeFnId::GetoptTakeThrow => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt_take_throw(ctx, inst)
        }),
        RuntimeFnId::GetoptTakeLongOptions => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt_take_long_options(ctx, inst)
        }),
        RuntimeFnId::GetoptSettle => Some({
            crate::codegen::lower_inst::builtins::getopt::lower_getopt_settle(ctx, inst)
        }),
        RuntimeFnId::GetCfgVar => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_get_cfg_var(ctx, inst)
        }),
        RuntimeFnId::GetIncludePath => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_get_include_path(ctx, inst)
        }),
        RuntimeFnId::IniParseQuantity => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_ini_parse_quantity(ctx, inst)
        }),
        RuntimeFnId::ParseIniFile => Some({
            crate::codegen::lower_inst::builtins::parse_ini::lower_parse_ini_file(ctx, inst)
        }),
        RuntimeFnId::ParseIniString => Some({
            crate::codegen::lower_inst::builtins::parse_ini::lower_parse_ini_string(ctx, inst)
        }),
        RuntimeFnId::PhpIniLoadedFile => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_php_ini_loaded_file(ctx, inst)
        }),
        RuntimeFnId::PhpIniScannedFiles => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_php_ini_scanned_files(ctx, inst)
        }),
        RuntimeFnId::ElephcIniSetIncludePath => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_ini_set_include_path(ctx, inst)
        }),
        RuntimeFnId::SetIncludePath => Some({
            crate::codegen::lower_inst::builtins::ini_config::lower_set_include_path(ctx, inst)
        }),
        RuntimeFnId::SetTimeLimit => Some({
            crate::codegen::lower_inst::builtins::time_limit::lower_set_time_limit(ctx, inst)
        }),
        RuntimeFnId::ElephcIniTimeLimitGet => Some({
            crate::codegen::lower_inst::builtins::time_limit::lower_ini_time_limit_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniTimeLimitSet => Some({
            crate::codegen::lower_inst::builtins::time_limit::lower_ini_time_limit_set(ctx, inst)
        }),
        RuntimeFnId::Assert => Some({
            crate::codegen::lower_inst::builtins::assert::lower_assert(ctx, inst)
        }),
        RuntimeFnId::AssertOptions => Some({
            crate::codegen::lower_inst::builtins::assert::lower_assert_options(ctx, inst)
        }),
        RuntimeFnId::ElephcAssertionsEnabled => Some({
            crate::codegen::lower_inst::builtins::assert::lower_assertions_enabled(ctx, inst)
        }),
        RuntimeFnId::ElephcIniAssertGet => Some({
            crate::codegen::lower_inst::builtins::assert::lower_ini_assert_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniAssertSet => Some({
            crate::codegen::lower_inst::builtins::assert::lower_ini_assert_set(ctx, inst)
        }),
        RuntimeFnId::ElephcIniHighlightGet => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_ini_highlight_get(ctx, inst)
        }),
        RuntimeFnId::ElephcIniHighlightSet => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_ini_highlight_set(ctx, inst)
        }),
        RuntimeFnId::HighlightString => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_highlight(ctx, inst, crate::codegen_support::runtime::KIND_SOURCE)
        }),
        RuntimeFnId::HighlightFile => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_highlight(ctx, inst, crate::codegen_support::runtime::KIND_FILE)
        }),
        RuntimeFnId::ShowSource => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_highlight(ctx, inst, crate::codegen_support::runtime::KIND_SHOW)
        }),
        RuntimeFnId::PhpStripWhitespace => Some({
            crate::codegen::lower_inst::builtins::highlight::lower_highlight(ctx, inst, crate::codegen_support::runtime::KIND_STRIP)
        }),
        RuntimeFnId::GetBrowser => Some(crate::codegen::lower_inst::builtins::get_browser::lower_get_browser(ctx, inst)),
        RuntimeFnId::Getmypid => Some({
            crate::codegen::lower_inst::builtins::system::lower_getmypid(ctx, inst)
        }),
        RuntimeFnId::Getmyuid => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_script_identity(ctx, inst, "getmyuid", crate::codegen_support::runtime::SCRIPT_UID)
        }),
        RuntimeFnId::Getmygid => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_script_identity(ctx, inst, "getmygid", crate::codegen_support::runtime::SCRIPT_GID)
        }),
        RuntimeFnId::Getmyinode => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_script_identity(ctx, inst, "getmyinode", crate::codegen_support::runtime::SCRIPT_INODE)
        }),
        RuntimeFnId::Getlastmod => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_script_identity(ctx, inst, "getlastmod", crate::codegen_support::runtime::SCRIPT_MTIME)
        }),
        RuntimeFnId::GetCurrentUser => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_get_current_user(ctx, inst)
        }),
        RuntimeFnId::Getrusage => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_getrusage(ctx, inst)
        }),
        RuntimeFnId::SysGetloadavg => Some({
            crate::codegen::lower_inst::builtins::process_info::lower_sys_getloadavg(ctx, inst)
        }),
        RuntimeFnId::NlLanginfo => Some({
            crate::codegen::lower_inst::builtins::locale_info::lower_nl_langinfo(ctx, inst)
        }),
        RuntimeFnId::Localeconv => Some({
            crate::codegen::lower_inst::builtins::locale_info::lower_localeconv(ctx, inst)
        }),
        RuntimeFnId::TimeNanosleep => Some({
            crate::codegen::lower_inst::builtins::time_sleep::lower_time_nanosleep(ctx, inst)
        }),
        RuntimeFnId::TimeSleepUntil => Some({
            crate::codegen::lower_inst::builtins::time_sleep::lower_time_sleep_until(ctx, inst)
        }),
        RuntimeFnId::Chroot => Some({
            crate::codegen::lower_inst::builtins::process_title::lower_chroot(ctx, inst)
        }),
        RuntimeFnId::CliSetProcessTitle => Some({
            crate::codegen::lower_inst::builtins::process_title::lower_cli_set_process_title(ctx, inst)
        }),
        RuntimeFnId::CliGetProcessTitle => Some({
            crate::codegen::lower_inst::builtins::process_title::lower_cli_get_process_title(ctx, inst)
        }),
        RuntimeFnId::Openlog => Some(crate::codegen::lower_inst::builtins::syslog::lower_openlog(ctx, inst)),
        RuntimeFnId::Syslog => Some(crate::codegen::lower_inst::builtins::syslog::lower_syslog(ctx, inst)),
        RuntimeFnId::Mail => Some(crate::codegen::lower_inst::builtins::mail::lower_mail(ctx, inst)),
        RuntimeFnId::ElephcSetSyslogFilter => {
            Some(crate::codegen::lower_inst::builtins::syslog::lower_set_syslog_filter(ctx, inst))
        }
        RuntimeFnId::Closelog => Some(crate::codegen::lower_inst::builtins::syslog::lower_closelog(ctx, inst)),
        RuntimeFnId::Gmdate => Some({
            crate::codegen::lower_inst::builtins::system::lower_gmdate(ctx, inst)
        }),
        RuntimeFnId::Gmmktime => Some({
            crate::codegen::lower_inst::builtins::system::lower_gmmktime(ctx, inst)
        }),
        RuntimeFnId::Header => Some({
            crate::codegen::lower_inst::builtins::system::lower_header(ctx, inst)
        }),
        RuntimeFnId::Hrtime => Some({
            crate::codegen::lower_inst::builtins::system::lower_hrtime(ctx, inst)
        }),
        RuntimeFnId::HttpResponseCode => Some({
            crate::codegen::lower_inst::builtins::system::lower_http_response_code(ctx, inst)
        }),
        RuntimeFnId::JsonDecode => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_decode(ctx, inst)
        }),
        RuntimeFnId::JsonDecodeCount => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_decode_count(ctx, inst)
        }),
        RuntimeFnId::JsonEncode => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_encode(ctx, inst)
        }),
        RuntimeFnId::JsonEncodeStr => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_encode_str(ctx, inst)
        }),
        RuntimeFnId::JsonLastError => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_last_error(ctx, inst)
        }),
        RuntimeFnId::JsonLastErrorMsg => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_last_error_msg(ctx, inst)
        }),
        RuntimeFnId::JsonValidate => Some({
            crate::codegen::lower_inst::builtins::json::lower_json_validate(ctx, inst)
        }),
        RuntimeFnId::Localtime => Some({
            crate::codegen::lower_inst::builtins::system::lower_localtime(ctx, inst)
        }),
        RuntimeFnId::MemoryGetAllocations
        | RuntimeFnId::MemoryGetFrees
        | RuntimeFnId::MemoryGetPeakUsage
        | RuntimeFnId::MemoryGetUsage
        | RuntimeFnId::MemoryResetPeakUsage
        => Some(crate::codegen::lower_inst::builtins::memory::lower(ctx, inst, target)),
        RuntimeFnId::ElephcSetDisplayErrors => Some({
            crate::codegen::lower_inst::builtins::memory::lower_set_display_errors(ctx, inst)
        }),
        RuntimeFnId::ElephcSetMemoryLimit => Some({
            crate::codegen::lower_inst::builtins::memory::lower_set_memory_limit(ctx, inst)
        }),
        RuntimeFnId::Microtime => Some({
            crate::codegen::lower_inst::builtins::system::lower_microtime(ctx, inst)
        }),
        RuntimeFnId::Mktime => Some({
            crate::codegen::lower_inst::builtins::system::lower_mktime(ctx, inst)
        }),
        RuntimeFnId::Passthru => Some({
            crate::codegen::lower_inst::builtins::exec::lower_passthru(ctx, inst)
        }),
        RuntimeFnId::PhpUname => Some({
            crate::codegen::lower_inst::builtins::system::lower_php_uname(ctx, inst)
        }),
        RuntimeFnId::Phpversion => Some({
            crate::codegen::lower_inst::builtins::lower_phpversion(ctx, inst)
        }),
        RuntimeFnId::PregLastError => Some({
            crate::codegen::lower_inst::builtins::regex_errors::lower_preg_last_error(ctx, inst)
        }),
        RuntimeFnId::PregLastErrorMsg => Some({
            crate::codegen::lower_inst::builtins::regex_errors::lower_preg_last_error_msg(ctx, inst)
        }),
        RuntimeFnId::PregMatch => Some({
            crate::codegen::lower_inst::builtins::regex::lower_preg_match(ctx, inst)
        }),
        RuntimeFnId::PregMatchAll => Some({
            crate::codegen::lower_inst::builtins::regex::lower_preg_match_all(ctx, inst)
        }),
        RuntimeFnId::PregReplace => Some({
            crate::codegen::lower_inst::builtins::regex::lower_preg_replace(ctx, inst)
        }),
        RuntimeFnId::PregSplit => Some({
            crate::codegen::lower_inst::builtins::regex::lower_preg_split(ctx, inst)
        }),
        RuntimeFnId::PregCompile => Some({
            crate::codegen::lower_inst::builtins::regex_compiled::lower_preg_compile(ctx, inst)
        }),
        RuntimeFnId::PregFree => Some({
            crate::codegen::lower_inst::builtins::regex_compiled::lower_preg_free(ctx, inst)
        }),
        RuntimeFnId::PregMatchCompiled => Some({
            crate::codegen::lower_inst::builtins::regex_compiled::lower_preg_match_compiled(ctx, inst)
        }),
        RuntimeFnId::Putenv => Some({
            crate::codegen::lower_inst::builtins::system::lower_putenv(ctx, inst)
        }),
        RuntimeFnId::Serialize => Some({
            crate::codegen::lower_inst::builtins::serialize::lower_serialize(ctx, inst)
        }),
        RuntimeFnId::ShellExec => Some({
            crate::codegen::lower_inst::builtins::exec::lower_shell_exec(ctx, inst)
        }),
        RuntimeFnId::Sleep => Some({
            crate::codegen::lower_inst::builtins::system::lower_sleep(ctx, inst)
        }),
        RuntimeFnId::Strtotime => Some({
            crate::codegen::lower_inst::builtins::system::lower_strtotime(ctx, inst)
        }),
        _ => None,
    }
}

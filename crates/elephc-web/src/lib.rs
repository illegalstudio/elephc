//! Purpose:
//! C-ABI surface for the elephc `--web` prefork HTTP server bridge. Exposes the
//! server entry point and (in later phases) request/response marshaling under
//! `#[no_mangle] extern "C"` symbols the compiled PHP program calls/links.
//!
//! Called from:
//! - Compiled `--web` binaries: the emitted process entry tail-calls
//!   `elephc_web_run`; the staticlib is linked via the `BRIDGES` table in
//!   `crate::linker`.
//! - Tests: directly through the `rlib` crate type.
//!
//! Key details:
//! - Every handler-owning process executes PHP serially, so request/response
//!   data lives in process statics without cross-thread mutation.

mod exec_timeout;
mod files_tree;
mod forwarded;
mod handler_broker;
mod handler_ipc;
mod input;
mod isolated_worker;
mod listener;
mod multipart;
mod parse_body;
mod probe_route;
mod request_env;
mod request_state;
mod server;
mod session;
mod trans_sid;
mod uploads;
mod worker;
mod process;

// The test binary has no compiled PHP host, so the memory charges resolve to the contract
// crate's fake one.
#[cfg(test)]
elephc_memory_contract::test_host!();

pub use process::{elephc_web_application_popen, elephc_web_application_system};

// Re-exported so the compiled `--web` prelude can bound and convert request input.
pub use input::{
    elephc_web_cookie_query, elephc_web_input_exceeded, elephc_web_input_limits,
    elephc_web_input_nesting,
};

// Re-exported so the compiled `--web` runtime's `__rt_stdout_write` capture
// branch links against the real per-request output sink (defined in
// `request_state`), which replaced the Phase-1 no-op stub.
pub use request_state::elephc_web_write;

// Re-exported so the compiled `--web` web prelude can link against all
// request-inspection getters exposed as C-ABI symbols by the bridge.
pub use request_state::{
    elephc_web_body_len, elephc_web_body_ptr, elephc_web_env_count, elephc_web_env_name,
    elephc_web_env_value, elephc_web_header_count, elephc_web_header_name, elephc_web_header_value,
    elephc_web_exit_hook, elephc_web_files_wire,
    elephc_web_method, elephc_web_multipart_query, elephc_web_path, elephc_web_protocol, elephc_web_query_string,
    elephc_web_remote_addr, elephc_web_remote_port, elephc_web_request_scheme,
    elephc_web_request_time, elephc_web_request_time_float, elephc_web_server_addr,
    elephc_web_server_port, elephc_web_is_https,
    elephc_web_uri,
};

// Re-exported for the injected `request_parse_body()`.
pub use parse_body::{
    elephc_web_parse_body, elephc_web_parse_body_len, elephc_web_parse_body_option, elephc_web_parse_body_ptr,
};

// Re-exported so the compiled `--web` runtime routines (`__rt_header`,
// `__rt_http_response_code`, `__rt_flush`) can link against the response-control setters.
pub use request_state::{
    elephc_web_default_content_type, elephc_web_exit_begin, elephc_web_exit_pending, elephc_web_flush,
    elephc_web_handle_uncaught_exception, elephc_web_header, elephc_web_header_remove, elephc_web_remove_cookie, elephc_web_response_start,
    elephc_web_response_header_line, elephc_web_set_status,
};

// Re-exported so the compiled `--web` web prelude can link against all session
// C-ABI bridge symbols defined in `session/` (state, file I/O, ID generation,
// and wire-format entry accessors — see `session::mod` for the submodule
// breakdown). ⚠️ Every new `#[no_mangle]` session symbol must be added here —
// a miss is invisible until a `--web` link fails.
pub use session::{
    elephc_web_session_abort, elephc_web_session_array_to_wire, elephc_web_session_count_entries,
    elephc_web_session_file_warning, elephc_web_session_wire_complete,
    elephc_web_session_wire_to_array,
    elephc_web_session_count_entries_bin, elephc_web_session_count_entries_bin_bytes,
    elephc_web_session_count_entries_bytes, elephc_web_session_create_id,
    elephc_web_session_data_len, elephc_web_session_data_stage,
    elephc_web_session_destroy, elephc_web_session_entry_key, elephc_web_session_entry_key_bin,
    elephc_web_session_entry_key_bin_bytes, elephc_web_session_entry_key_bytes,
    elephc_web_session_entry_value, elephc_web_session_entry_value_bin,
    elephc_web_session_entry_value_bin_bytes, elephc_web_session_entry_value_bytes,
    elephc_web_session_file_exists, elephc_web_session_gc, elephc_web_session_get_auto_start,
    elephc_web_session_get_cache_expire, elephc_web_session_get_cache_limiter,
    elephc_web_session_get_cookie_domain, elephc_web_session_get_cookie_httponly,
    elephc_web_session_get_cookie_lifetime, elephc_web_session_get_cookie_partitioned,
    elephc_web_session_get_cookie_path,
    elephc_web_session_get_cookie_samesite, elephc_web_session_get_cookie_secure,
    elephc_web_session_get_gc_divisor, elephc_web_session_get_gc_maxlifetime,
    elephc_web_session_get_gc_probability, elephc_web_session_get_id,
    elephc_web_session_get_lazy_write, elephc_web_session_get_name,
    elephc_web_session_get_referer_check, elephc_web_session_get_save_path,
    elephc_web_session_get_serialize_handler, elephc_web_session_get_sid_bits_per_character,
    elephc_web_session_get_sid_length, elephc_web_session_get_status,
    elephc_web_session_get_strict_mode, elephc_web_session_get_trans_sid_hosts,
    elephc_web_session_get_trans_sid_tags, elephc_web_session_get_upload_progress_cleanup,
    elephc_web_session_get_upload_progress_enabled, elephc_web_session_get_upload_progress_freq,
    elephc_web_session_get_upload_progress_min_freq, elephc_web_session_get_upload_progress_name,
    elephc_web_session_get_upload_progress_prefix, elephc_web_session_get_use_cookies,
    elephc_web_session_get_use_only_cookies, elephc_web_session_get_use_trans_sid,
    elephc_web_session_last_read_ok, elephc_web_session_read, elephc_web_session_read_bytes,
    elephc_web_session_clear_id, elephc_web_session_reset, elephc_web_session_bool_text_get,
    elephc_web_session_publish_id, elephc_web_session_sid, elephc_web_session_sid_defined,
    elephc_web_session_bool_text_has, elephc_web_session_bool_text_set,
    elephc_web_session_set_auto_start, elephc_web_session_set_cache_expire,
    elephc_web_session_set_cache_limiter, elephc_web_session_set_cookie_params,
    elephc_web_session_set_gc_divisor, elephc_web_session_set_gc_maxlifetime,
    elephc_web_session_set_gc_probability, elephc_web_session_set_id,
    elephc_web_session_set_lazy_write, elephc_web_session_set_name,
    elephc_web_session_set_referer_check, elephc_web_session_set_save_path,
    elephc_web_session_set_serialize_handler, elephc_web_session_set_sid_bits_per_character,
    elephc_web_session_set_sid_length, elephc_web_session_set_status,
    elephc_web_session_set_strict_mode, elephc_web_session_set_trans_sid_hosts,
    elephc_web_session_set_trans_sid_tags, elephc_web_session_set_upload_progress_cleanup,
    elephc_web_session_set_upload_progress_enabled, elephc_web_session_set_upload_progress_freq,
    elephc_web_session_set_upload_progress_min_freq, elephc_web_session_set_upload_progress_name,
    elephc_web_session_set_upload_progress_prefix, elephc_web_session_set_use_cookies,
    elephc_web_session_set_use_only_cookies, elephc_web_session_set_use_trans_sid,
    elephc_web_session_should_gc, elephc_web_session_snapshot,
    elephc_web_session_snapshot_bytes, elephc_web_session_touch,
    elephc_web_session_write, elephc_web_session_write_bytes,
};

/// Returns the elephc-web C ABI version. Bumped when the exported symbol set or
/// any symbol's signature changes shape.
#[no_mangle]
pub extern "C" fn elephc_web_version() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the crate links and the ABI version constant is the v1 value.
    #[test]
    fn version_is_one() {
        assert_eq!(elephc_web_version(), 1);
    }
}

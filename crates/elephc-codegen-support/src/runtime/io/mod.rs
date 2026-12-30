//! Purpose:
//! Collects file, directory, path, stat, CSV, glob, and descriptor runtime emitters.
//! The module owns re-export wiring for helpers that adapt PHP I/O builtins to libc and runtime arrays.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` during the I/O runtime section.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.

/// Shortest scheme a `scheme://` path can name, and therefore the index every
/// wrapper-dispatch scan starts its `://` search at.
///
/// PHP requires `n > 1` in `php_stream_locate_url_wrapper`: a single-letter scheme
/// is a Windows drive letter, never a wrapper. Measured against reference PHP -
/// `stream_wrapper_register("f", "W")` returns true and `f` appears in
/// `stream_get_wrappers()`, but `f://x` never reaches the wrapper. Starting the scan
/// here is what enforces it: a `://` at index 0 or 1 is simply never found.
pub const MIN_WRAPPER_SCHEME_LEN: usize = 2;

pub mod basename;
pub mod backtrace_arg;
pub mod backtrace_variadic;
pub mod cstr;
pub mod csv_controls;
pub mod csv_parse;
pub mod disk_space;
pub mod dirname;
pub mod dirname_levels;
pub mod feof;
pub mod fgetcsv;
pub mod fgets;
pub mod file;
pub mod file_get_contents;
pub mod file_get_contents_range;
pub mod file_get_contents_url;
pub mod file_get_contents_wrapper;
pub mod file_put_contents;
pub mod fileinfo_streams;
pub mod fileinfo_stat;
pub mod fileinfo_cast;
pub mod fd_write;
pub mod fnmatch;
pub mod fopen;
pub mod fopen_php_url;
pub mod simplexml_wrapper_failure;
pub mod fputcsv;
pub mod fread;
pub mod fwrite;
pub mod http_response;
pub mod response_metadata;
pub mod php_input;
pub mod stdout_write;
pub mod stream_write_notice;
pub mod ob_buffer;
pub mod ob_pop;
pub mod ob_process;
pub mod ob_eval_handler;
pub mod ob_handler;
pub mod ob_status;
pub mod phar_read;
pub mod phar_write;
pub mod fs;
pub mod getcwd;
pub mod gethostname;
pub mod gethostbyname;
pub mod gethostbyaddr;
pub mod getprotobyname;
pub mod getprotobynumber;
pub mod getservbyname;
pub mod getservbyport;
pub mod glob;
pub mod protoent;
pub mod servent;
pub mod modify;
pub mod modify_x86_64;
pub mod principal_lookup;
pub mod pathinfo_array;
pub mod pathinfo_str;
pub mod realpath;
pub mod scandir;
pub mod stat;
pub mod stat_array;
pub mod stat_ext;
pub mod stat_mode_access;
pub mod socket_addr;
pub mod resolve_host;
pub mod resolve_host_v6;
pub mod inet6_pton;
pub mod stream_socket_client_v6;
pub mod stream_socket_server_v6;
pub mod build_sockaddr_in6;
pub mod opendir_glob;
pub mod socket_scheme;
pub mod format_sockaddr;
pub mod data_stream;
pub mod stream_bunzip;
pub mod stream_decode_buffer;
pub mod stream_filter;
pub mod stream_inflate;
pub mod stream_inner_sources;
pub mod include_open;
pub mod include_read;
pub mod url_password;
pub mod ob_handler_fatal;
pub mod stream_php_filter;
pub mod stream_url_contents;
pub mod fsockopen;
pub mod ftp;
pub mod http;
pub mod https;
pub mod notification;
pub mod stream_wrapper_register;
pub mod stream_wrapper_unregister;
pub mod stream_registry;
pub mod http_build_request;
pub mod stream_context_get_ssl_peer_name;
pub mod apply_socket_opts;
pub mod stream_context_get_bool_option;
pub mod stream_context_get_int_option;
pub mod stream_context_get_string_option;
pub mod stream_context_set_option_4;
pub mod stream_get_contents;
pub mod stream_get_line;
pub mod read_ahead;
pub mod stream_get_meta_data;
pub mod zip_stream_meta;
pub mod stream_wrapper_class;
pub mod stream_socket_accept;
pub mod stream_socket_client;
pub mod pclose;
pub mod popen;
pub mod opendir;
pub mod readdir;
pub mod closedir;
pub mod rewinddir;
pub mod stream_socket_get_name;
pub mod stream_socket_pair;
pub mod stream_socket_recvfrom;
pub mod stream_socket_sendto;
pub mod socket_backlog;
pub mod stream_socket_server;
pub mod stream_socket_shutdown;
pub mod unix_socket_client;
pub mod unix_socket_server;
pub mod stream_isatty;
pub mod stream_select;
pub mod stream_set_blocking;
pub mod stream_set_timeout;
pub mod streams_ext;
pub mod symlink;
pub mod tempnam;
pub mod path_is_wrapper;
pub mod readfile_wrapper;
pub mod user_filter;
pub mod user_filter_lifecycle;
pub mod user_filter_brigade;
pub mod stash_connect_host;
pub mod touch_meta_array;
pub mod user_wrapper;
pub mod user_wrapper_unbox;
pub mod user_wrapper_cast;
pub mod user_wrapper_dir;
pub mod user_wrapper_path_op;
pub mod user_wrapper_set_option;
pub mod user_wrapper_url_stat;
pub mod print_r_walk;
pub mod print_r_buffer;
pub mod debug_zval;
pub mod var_dump_object;
pub mod var_dump_walk;

pub use basename::emit_basename;
pub use backtrace_arg::emit_backtrace_print_arg;
pub use backtrace_variadic::{
    emit_backtrace_print_variadic, VARIADIC_BOXED, VARIADIC_NAMED_ONLY, VARIADIC_SENSITIVE,
};
pub use cstr::emit_cstr;
pub use disk_space::emit_disk_space;
pub use dirname::emit_dirname;
pub use dirname_levels::emit_dirname_levels;
pub use feof::emit_feof;
pub use fgetcsv::emit_fgetcsv;
pub use fgets::emit_fgets;
pub use file::emit_file;
pub use file_get_contents::emit_file_get_contents;
pub use file_get_contents_range::{
    emit_file_get_contents_range, FILE_GET_CONTENTS_SEEK_MESSAGES,
};
pub use file_get_contents_url::emit_file_get_contents_url;
pub use file_get_contents_wrapper::emit_file_get_contents_wrapper;
pub use fd_write::emit_fd_write;
pub use file_put_contents::emit_file_put_contents;
pub use fileinfo_streams::emit_fileinfo_streams;
pub use fnmatch::emit_fnmatch;
pub use fopen::emit_fopen;
pub use simplexml_wrapper_failure::emit_simplexml_wrapper_failure;
pub use fputcsv::emit_fputcsv;
pub use fread::emit_fread;
pub use fwrite::emit_fwrite;
pub use http_response::{emit_flush, emit_header, emit_http_response_code};
pub use php_input::emit_php_input;
pub use stdout_write::emit_stdout_write;
pub use stream_write_notice::emit_stream_write_notice;
pub use phar_read::emit_phar_read;
pub use fopen_php_url::emit_fopen_php_url;
pub use phar_write::emit_phar_write;
pub use fs::emit_fs;
pub use getcwd::emit_getcwd;
pub use gethostname::emit_gethostname;
pub use gethostbyname::emit_gethostbyname;
pub use gethostbyaddr::emit_gethostbyaddr;
pub use getprotobyname::emit_getprotobyname;
pub use getprotobynumber::emit_getprotobynumber;
pub use getservbyname::emit_getservbyname;
pub use getservbyport::emit_getservbyport;
pub use glob::emit_glob;
pub use protoent::emit_protoent_load;
pub use servent::emit_servent_load;
pub use modify::emit_modify;
pub use principal_lookup::emit_principal_lookup;
pub use pathinfo_array::emit_pathinfo_array;
pub use pathinfo_str::emit_pathinfo_str;
pub use realpath::emit_realpath;
pub use scandir::emit_scandir;
pub use stat::emit_stat;
pub use stat_array::emit_stat_array;
pub use stat_ext::emit_stat_ext;
pub use stat_mode_access::emit_stat_mode_access;
pub use socket_addr::emit_inet_addr_parse;
pub use resolve_host::emit_resolve_host;
pub use resolve_host_v6::emit_resolve_host_v6;
pub use inet6_pton::emit_inet6_pton;
pub use stream_socket_client_v6::emit_stream_socket_client_v6;
pub use stream_socket_server_v6::emit_stream_socket_server_v6;
pub use build_sockaddr_in6::emit_build_sockaddr_in6;
pub use opendir_glob::emit_opendir_glob;
pub use socket_scheme::emit_addr_is_udp;
pub use format_sockaddr::{
    emit_format_sockaddr_in, emit_format_sockaddr_in6, emit_format_sockaddr_unix,
};
pub use data_stream::emit_data_stream;
pub use stream_bunzip::emit_stream_bunzip;
pub use stream_decode_buffer::emit_stream_decode_buffer;
pub use stream_filter::emit_apply_stream_filter;
pub use stream_inflate::emit_stream_inflate;
pub use stream_inner_sources::emit_stream_inner_sources;
pub use include_open::emit_include_open;
pub use include_read::emit_include_read;
pub use url_password::emit_url_password;
pub use ob_handler_fatal::emit_ob_handler_fatal;
pub use stream_php_filter::emit_stream_php_filter;
pub use stream_url_contents::{emit_stream_url_contents, emit_stream_url_data, FLAG_INCLUDE};
pub use fsockopen::emit_fsockopen;
pub use ftp::emit_ftp;
pub use http::emit_http;
pub use https::emit_https;
pub use stream_wrapper_register::emit_stream_wrapper_register;
pub use stream_wrapper_unregister::emit_stream_wrapper_unregister;
pub use stream_registry::emit_stream_registry;
pub use http_build_request::emit_http_build_request;
pub use stream_context_get_ssl_peer_name::emit_get_ssl_peer_name;
pub use apply_socket_opts::{
    emit_apply_socket_bindto, emit_apply_socket_client_opts, emit_apply_socket_server_opts,
};
pub use stream_context_get_bool_option::emit_get_bool_context_option;
pub use stream_context_get_int_option::emit_get_int_context_option;
pub use stream_context_get_string_option::emit_get_string_context_option;
pub use stream_context_set_option_4::emit_stream_context_set_option_4;
pub use stream_get_contents::emit_stream_get_contents;
pub use stream_get_line::emit_stream_get_line;
pub use read_ahead::{emit_read_ahead, RAW_COUNT_SYMBOL as READ_AHEAD_RAW_COUNT_SYMBOL};
pub use stream_get_meta_data::emit_stream_get_meta_data;
pub use zip_stream_meta::emit_zip_register_stream_meta;
pub use stream_wrapper_class::emit_stream_wrapper_class;
pub use stream_socket_accept::emit_stream_socket_accept;
pub use stream_socket_client::emit_stream_socket_client;
pub use pclose::emit_pclose;
pub use popen::emit_popen;
pub use opendir::emit_opendir;
pub use readdir::emit_readdir;
pub use closedir::emit_closedir;
pub use rewinddir::emit_rewinddir;
pub use stream_socket_get_name::emit_stream_socket_get_name;
pub use stream_socket_pair::emit_stream_socket_pair;
pub use stream_socket_recvfrom::emit_stream_socket_recvfrom;
pub use stream_socket_sendto::emit_stream_socket_sendto;
pub use socket_backlog::emit_socket_backlog;
pub use stream_socket_server::emit_stream_socket_server;
pub use stream_socket_shutdown::emit_stream_socket_shutdown;
pub use unix_socket_client::emit_unix_socket_client;
pub use unix_socket_server::emit_unix_socket_server;
pub use stream_isatty::emit_stream_isatty;
pub use stream_select::emit_stream_select;
pub use stream_set_blocking::emit_stream_set_blocking;
pub use stream_set_timeout::emit_stream_set_timeout;
pub use streams_ext::emit_streams_ext;
pub use symlink::emit_symlink;
pub use tempnam::emit_tempnam;
pub use user_filter::{
    emit_apply_user_stream_filter, emit_resolve_user_filter_id,
    emit_stream_filter_attach_user, emit_stream_filter_register,
};
pub use user_filter_brigade::emit_user_filter_brigade_invoke;
pub use user_wrapper::emit_stream_close_mode;
pub use user_filter_lifecycle::emit_user_filter_release_fd;
pub use user_wrapper::{
    emit_box_wrapper_stat_result, emit_user_wrapper_fclose, emit_user_wrapper_feof,
    emit_user_wrapper_fflush, emit_user_wrapper_flock, emit_user_wrapper_fread,
    emit_user_wrapper_fseek, emit_user_wrapper_fstat, emit_user_wrapper_ftell,
    emit_user_wrapper_ftruncate, emit_user_wrapper_fwrite,
};
pub use user_wrapper_unbox::emit_wrapper_unbox_int;
pub use path_is_wrapper::emit_path_is_wrapper;
pub use readfile_wrapper::emit_readfile_wrapper;
pub use user_wrapper_cast::emit_user_wrapper_stream_cast;
pub use user_wrapper_dir::{
    emit_user_wrapper_dir_closedir, emit_user_wrapper_dir_readdir, emit_user_wrapper_dir_rewinddir,
    emit_user_wrapper_opendir,
};
pub use user_wrapper_path_op::{emit_user_wrapper_path_op, emit_user_wrapper_rename};
pub use stash_connect_host::emit_stash_connect_host;
pub use notification::emit_fire_notification;
pub use touch_meta_array::emit_touch_meta_array;
pub use user_wrapper_set_option::emit_user_wrapper_set_option;
pub use user_wrapper_url_stat::{
    emit_user_wrapper_url_stat, emit_user_wrapper_url_stat_field,
};
pub use print_r_walk::{
    emit_print_r_close, emit_print_r_hash, emit_print_r_indexed, emit_print_r_int_key,
    emit_print_r_open, emit_print_r_spaces, emit_print_r_str_key, emit_print_r_value,
};
pub use print_r_buffer::{
    emit_pr_append, emit_pr_finish, emit_pr_write,
};
pub use ob_buffer::{
    emit_ob_append, emit_ob_contents, emit_ob_flush_all, emit_ob_gated_ops, emit_ob_get_pop_ops,
    emit_ob_pop_free, emit_ob_process_and_write, emit_ob_queries, emit_ob_start, OB_MAX_LEVELS,
};
pub use ob_handler::{
    emit_ob_apply_handler, emit_ob_eval_trampoline, emit_ob_invoke_descriptor,
    emit_ob_notice_named, emit_ob_result_to_bytes,
};
pub use ob_status::{emit_ob_get_status, emit_ob_list_handlers, emit_ob_status_entry};
pub use debug_zval::emit_debug_zval_helpers;
pub use var_dump_object::{
    emit_var_dump_emit_object_key, emit_var_dump_emit_recursion_line,
    emit_var_dump_emit_uninit_line, emit_var_dump_object, emit_var_dump_open_object,
    emit_vd_obj_count, emit_vd_obj_desc, emit_vd_seen_find, emit_vd_seen_pop, emit_vd_seen_push,
};
pub use var_dump_walk::{
    emit_var_dump_array_bool, emit_var_dump_array_float, emit_var_dump_array_int,
    emit_var_dump_array_str, emit_var_dump_close_container, emit_var_dump_emit_bool_line,
    emit_var_dump_emit_callable, emit_var_dump_emit_float_line, emit_var_dump_emit_indexed_key,
    emit_var_dump_emit_int_line, emit_var_dump_emit_null_line, emit_var_dump_emit_string_key,
    emit_var_dump_emit_string_line, emit_var_dump_hash, emit_var_dump_indent_step,
    emit_var_dump_indexed, emit_var_dump_open_container, emit_var_dump_pad, emit_var_dump_value,
    emit_var_dump_write,
};

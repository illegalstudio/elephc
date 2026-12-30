//! Purpose:
//! Lowers filesystem metadata builtins for the EIR backend.
//! Reuses the shared runtime stat helpers instead of duplicating platform logic.
//!
//! Called from:
//! - `crate::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Path operands are already evaluated by EIR and are materialized into the
//!   string result registers expected by the shared runtime helpers.

use crate::{abi, callable_descriptor, emit_box_current_value_as_mixed, NULL_SENTINEL};
use crate::platform::Arch;
use crate::{CodegenIrError, Result};
use elephc_ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use elephc_types::PhpType;

use super::super::super::context::FunctionContext;
use super::{expect_operand, load_value_to_first_int_arg, store_if_result};
use super::super::resolve_int_operand_to_result;

const STREAM_METADATA_SLOT: usize = 14;
const STREAM_WRAPPER_UNLINK_SLOT: usize = 15;
const STREAM_WRAPPER_MKDIR_SLOT: usize = 17;
const STREAM_WRAPPER_RMDIR_SLOT: usize = 18;
const STREAM_META_TOUCH: usize = 1;
const STREAM_META_OWNER_NAME: usize = 2;
const STREAM_META_OWNER: usize = 3;
const STREAM_META_GROUP_NAME: usize = 4;
const STREAM_META_GROUP: usize = 5;
const STREAM_META_ACCESS: usize = 6;
const STREAM_OPTION_BLOCKING: usize = 1;
const STREAM_OPTION_READ_TIMEOUT: usize = 4;
const TOUCH_ATIME_NOW: u8 = 1;
const TOUCH_MTIME_NOW: u8 = 2;
const TOUCH_BOTH_NOW: u8 = TOUCH_ATIME_NOW | TOUCH_MTIME_NOW;

pub mod phar_read;
pub mod fopen_core;
pub mod fopen_data;
pub mod fopen_network;
pub mod fopen_phar;
pub mod stream_context;
pub mod stream_copy_queries;
pub mod stream_filters;
pub mod stream_buckets;
pub mod stream_options;
pub mod stream_sockets;
pub mod stream_file_ops;
pub mod csv;
pub mod stream_file_dispatch;
pub mod host_directory_process;
pub mod proc_resources;
pub mod phar_write;
pub mod phar_metadata;
pub mod filesystem_ops;
pub mod filesystem_principals;
pub mod touch_pathinfo;
pub mod stat_ops;
pub mod wrapper_dispatch;
pub mod path_call_helpers;
pub mod stream_dispatch_helpers;
pub mod filter_helpers;
pub mod filter_dispatch;
pub mod stream_bucket_arch;
pub mod close_crypto_arch;
pub mod stream_read_helpers;
pub mod context_result_helpers;
pub mod pgsql_legacy;
pub mod pgsql_weak;
pub mod resource_handles;
pub mod seek_hash_arch;
pub mod boxing_helpers;
pub mod string_validation;
#[cfg(test)]
pub mod resource_tests;

use phar_read::*;
use fopen_data::*;
use fopen_network::*;
use fopen_phar::*;
use stream_file_dispatch::*;
use phar_write::*;
use filesystem_principals::*;
use touch_pathinfo::*;
use wrapper_dispatch::*;
use path_call_helpers::*;
use stream_dispatch_helpers::*;
use filter_helpers::*;
use stream_bucket_arch::*;
use close_crypto_arch::*;
use stream_read_helpers::*;
use context_result_helpers::*;
use resource_handles::*;
use seek_hash_arch::*;
use boxing_helpers::*;
use string_validation::*;

pub use phar_read::{
    lower_file_get_contents, lower_hash_file, lower_readfile,
};
pub use phar_read::{
    publish_dynamic_phar_function_pointers, publish_stream_url_needs,
};
pub use context_result_helpers::optional_const_string_operand;
pub use fopen_core::{
    lower_fopen,
};
pub use stream_context::{
    lower_stream_wrapper_register, lower_stream_wrapper_unregister, lower_stream_wrapper_restore, lower_stream_context_create,
    lower_stream_context_get_default, lower_stream_context_set_default, lower_stream_context_set_option, lower_stream_context_set_params,
    lower_stream_context_get_options, lower_stream_context_get_params, lower_stream_get_contents,
};
pub use stream_copy_queries::{
    lower_stream_copy_to_stream, lower_stream_get_line, lower_stream_get_meta_data, lower_stream_get_wrappers,
    lower_stream_get_transports, lower_stream_get_filters,
};
pub use stream_filters::{
    lower_stream_filter_register, lower_stream_filter_attach, lower_stream_filter_remove,
};
pub use stream_buckets::{
    lower_stream_bucket_new, lower_stream_bucket_make_writeable, lower_stream_bucket_append, lower_stream_bucket_prepend,
    lower_stream_is_local, lower_stream_supports_lock,
};
pub use stream_options::{
    lower_stream_isatty, lower_stream_set_blocking, lower_stream_set_chunk_size, lower_stream_set_buffer,
    lower_stream_set_timeout, lower_stream_select, lower_stream_resolve_include_path,
};
pub use stream_sockets::{
    lower_stream_socket_server, lower_stream_socket_client, lower_stream_socket_accept, lower_stream_socket_pair,
    lower_stream_socket_get_name, lower_stream_socket_shutdown, lower_stream_socket_enable_crypto, lower_stream_socket_recvfrom,
    lower_stream_socket_sendto,
};
pub use stream_file_ops::{
    emit_application_stream_closer,
    lower_fclose, lower_fread, lower_fwrite, lower_fprintf,
    lower_vfprintf, lower_fscanf, lower_fgets, lower_fgetc,
    lower_fpassthru,
};
pub use csv::{lower_fgetcsv, lower_fputcsv, lower_str_getcsv};
pub use stream_file_dispatch::{
    lower_feof, lower_ftell, lower_fseek, lower_rewind,
    lower_ftruncate, lower_fsync, lower_fflush, lower_fdatasync,
    lower_flock,
};
pub use host_directory_process::{
    lower_disk_free_space, lower_disk_total_space, lower_gethostname, lower_gethostbyname,
    lower_gethostbyaddr, lower_getprotobyname, lower_getprotobynumber, lower_getservbyname,
    lower_getservbyport, lower_opendir, lower_readdir, lower_closedir,
    lower_rewinddir, lower_popen, lower_pclose, lower_fsockopen,
    lower_file, lower_realpath, lower_realpath_cache_get, lower_realpath_cache_size,
};
pub use phar_write::{
    lower_file_put_contents, lower_elephc_phar_set_compression, lower_elephc_phar_get_metadata, lower_elephc_phar_get_stub,
    lower_elephc_phar_set_metadata, lower_elephc_phar_set_stub,
};
pub use phar_metadata::{
    lower_elephc_phar_archive_error, lower_elephc_phar_entry_op, lower_elephc_phar_has_entry,
    lower_elephc_phar_get_file_metadata, lower_elephc_phar_set_file_metadata, lower_elephc_phar_gzip_archive, lower_elephc_phar_bzip2_archive,
    lower_elephc_phar_decompress_archive, lower_elephc_phar_sign_openssl, lower_elephc_phar_sign_hash, lower_elephc_phar_set_zip_password,
    lower_elephc_phar_get_signature_hash, lower_elephc_phar_get_signature_type, lower_elephc_phar_list_entries,
};
pub use filesystem_ops::{
    lower_file_exists, lower_unlink, lower_mkdir, lower_rmdir,
    lower_chdir, lower_copy, lower_rename, lower_tempnam,
    lower_scandir, lower_glob, lower_chmod, lower_chown,
    lower_chgrp, lower_lchown, lower_lchgrp, lower_umask,
    lower_touch, lower_basename, lower_dirname, lower_fnmatch,
    lower_pathinfo,
};
pub use stat_ops::{
    lower_getcwd, lower_sys_get_temp_dir, lower_tmpfile, lower_filesize,
    lower_filemtime, lower_linkinfo, lower_symlink, lower_link,
    lower_readlink, lower_fileatime, lower_filectime, lower_fileperms,
    lower_fileowner, lower_filegroup, lower_fileinode, lower_filetype,
    lower_stat, lower_lstat, lower_fstat, lower_clearstatcache,
    lower_is_file, lower_is_dir, lower_is_readable, lower_is_writable,
    lower_is_writeable, lower_is_executable, lower_is_link,
};
pub use proc_resources::{
    lower_elephc_fd_stream, lower_elephc_proc_resource, lower_elephc_resource_close,
    lower_elephc_resource_kind, lower_elephc_resource_payload,
};
pub use boxing_helpers::box_owned_string_or_false_result;
pub use resource_handles::{load_any_resource_payload_to_result, load_stream_fd_to_result};
pub use string_validation::load_string_to_result;

/// Emits a literal `file_get_contents("phar://...")` payload through compile-time PHAR extraction.
///
/// The extracted bytes live in read-only `.data`, so a following `$offset`/`$length` window — which
/// trims its input in place and frees a failed read — would move and free a rodata pointer.
/// `persist` therefore copies the entry into an owned heap string before the window runs.
fn emit_literal_phar_file_get_contents_bytes(
    ctx: &mut FunctionContext<'_>,
    path: &str,
    persist: bool,
) {
    match crate::phar_stream::extract_phar_entry(path) {
        Some(payload) => emit_embedded_file_get_contents_bytes(ctx, &payload, persist),
        None => emit_failed_file_get_contents_bytes(ctx),
    }
}

/// Emits compile-time bytes as the `file_get_contents()` string result.
///
/// The payload lives in read-only `.data`; `persist` copies it into the heap when a following
/// `$offset`/`$length` window would otherwise trim and free a rodata pointer.
fn emit_embedded_file_get_contents_bytes(
    ctx: &mut FunctionContext<'_>,
    payload: &[u8],
    persist: bool,
) {
    let (symbol, len) = ctx.data.add_string(payload);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &symbol);
            ctx.emitter.instruction(&format!("mov x2, #{}", len));              // embedded payload byte length
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rax", &symbol);
            ctx.emitter.instruction(&format!("mov rdx, {}", len));              // embedded payload byte length
        }
    }
    if persist {
        abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    }
}

/// Emits the null string result that boxes to PHP `false` for a failed literal read.
fn emit_failed_file_get_contents_bytes(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, #0");                              // null string pointer asks the boxer for PHP false
            ctx.emitter.instruction("mov x2, #0");                              // clear the unused failure length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor eax, eax");                            // null string pointer asks the boxer for PHP false
            ctx.emitter.instruction("xor edx, edx");                            // clear the unused failure length
        }
    }
}

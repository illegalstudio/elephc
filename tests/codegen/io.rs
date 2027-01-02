//! Purpose:
//! Groups the I/O integration test submodules into the parent suite.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Submodules group focused fixtures for printing, files, streams, filesystem, misc, and related suites.

use crate::support::*;

#[path = "io/printing.rs"]
mod printing;
#[path = "io/debug_zval_dump.rs"]
mod debug_zval_dump;
#[path = "io/large_dump_output.rs"]
mod large_dump_output;
#[path = "io/output_buffering.rs"]
mod output_buffering;
#[path = "io/output_handler_lifecycle.rs"]
mod output_handler_lifecycle;
#[path = "io/output_handler_exceptions.rs"]
mod output_handler_exceptions;
#[path = "io/files.rs"]
mod files;
#[path = "io/streams.rs"]
pub(crate) mod streams;
#[path = "io/csv.rs"]
mod csv;
mod stream_callback_owners;
#[path = "io/filesystem.rs"]
mod filesystem;
#[path = "io/dir_object.rs"]
mod dir_object;
#[path = "io/misc.rs"]
mod misc;
#[path = "io/stat_ext.rs"]
mod stat_ext;
#[path = "io/paths/mod.rs"]
mod paths;
#[path = "io/modify.rs"]
mod modify;
#[path = "io/nul_byte_paths.rs"]
mod nul_byte_paths;
#[path = "io/path_contexts.rs"]
mod path_contexts;
#[path = "io/scandir.rs"]
mod scandir;
#[path = "io/streams_ext.rs"]
mod streams_ext;
#[path = "io/stream_runtime_wrappers.rs"]
mod stream_runtime_wrappers;
#[path = "io/high_fds.rs"]
mod high_fds;
#[path = "io/feof_short_read.rs"]
mod feof_short_read;
#[path = "io/tls_verify_options.rs"]
mod tls_verify_options;
#[path = "io/filtered_line_readers.rs"]
mod filtered_line_readers;
#[path = "io/symlinks.rs"]
mod symlinks;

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
#[path = "io/misc.rs"]
mod misc;
#[path = "io/stat_ext.rs"]
mod stat_ext;
#[path = "io/paths/mod.rs"]
mod paths;
#[path = "io/modify.rs"]
mod modify;
#[path = "io/streams_ext.rs"]
mod streams_ext;
#[path = "io/socket_options_php86.rs"]
mod socket_options_php86;
#[path = "io/stream_errors_php86.rs"]
mod stream_errors_php86;
#[path = "io/stream_filter_write_seek_mode_php86.rs"]
mod stream_filter_write_seek_mode_php86;
#[path = "io/php_filter_chains_php86.rs"]
mod php_filter_chains_php86;
#[path = "io/phar_php86.rs"]
mod phar_php86;
#[path = "io/stream_close_failure_php86.rs"]
mod stream_close_failure_php86;
#[path = "io/stream_crypto_status_php86.rs"]
mod stream_crypto_status_php86;
#[path = "io/stream_errors_corpus_php86.rs"]
mod stream_errors_corpus_php86;
#[path = "io/io_poll_php86.rs"]
mod io_poll_php86;
#[path = "io/high_fds.rs"]
mod high_fds;
#[path = "io/feof_short_read.rs"]
mod feof_short_read;
#[path = "io/symlinks.rs"]
mod symlinks;

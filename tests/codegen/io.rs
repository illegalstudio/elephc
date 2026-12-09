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
#[path = "io/by_ref_outputs.rs"]
mod by_ref_outputs;
#[path = "io/streams_ext.rs"]
mod streams_ext;
#[path = "io/high_fds.rs"]
mod high_fds;
#[path = "io/feof_short_read.rs"]
mod feof_short_read;
#[path = "io/symlinks.rs"]
mod symlinks;
#[path = "io/proc_open.rs"]
mod proc_open;

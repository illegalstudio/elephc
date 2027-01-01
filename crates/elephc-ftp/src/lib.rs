//! Purpose:
//! The `elephc_ftp` bridge: an FTP and explicit-FTPS client that reproduces
//! php-src's `ext/ftp` protocol engine (`ftp.c`) command for command, linked into
//! compiled programs that call `ftp_*` functions.
//!
//! Called from:
//! - Compiled PHP programs through the `elephc_ftp_*` entry points (`crate::abi`),
//!   declared by the compiler's ftp prelude as `extern "elephc_ftp"` functions.
//! - `cargo test -p elephc-ftp`, against the in-process server shared with the
//!   compiler's codegen tests.
//!
//! Key details:
//! - `session` owns the control connection and the single-reply commands, `data`
//!   the data connection, `transfer` the transfers and listings, `channel` the
//!   plain/TLS byte channel, `net` the socket primitives, `local` the two local
//!   file operations the prelude needs beside PHP streams.
//! - The bridge never touches a PHP stream. Transfers are exposed as steps; the
//!   prelude performs the stream I/O between them, so stream wrappers, filters
//!   and re-entrant calls behave as they do in PHP.
//! - Like php-src, `ftp_ssl_connect()` encrypts but does not authenticate the
//!   server: no certificate verification is performed.

mod abi;
mod channel;
mod data;
mod local;
mod monitoring;
mod net;
mod session;
mod tls;
mod transfer;

// The crate's own test binary links no compiled runtime, so the memory-limit host symbols a
// directory listing charges through resolve to the contract crate's fake host.
#[cfg(test)]
elephc_memory_contract::test_host!();

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../tests/codegen/support/ftp_server.rs"]
mod ftp_server;

#[cfg(test)]
mod tests;

pub use abi::*;

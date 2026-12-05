//! Purpose:
//! Groups the end-to-end `ext/curl` codegen fixtures.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext curl` through Rust's test harness.
//!
//! Key details:
//! - Every fixture here links the `elephc_curl` bridge, which in turn needs the managed
//!   native `curl`/`openssl`/`zlib` archives. `super::support::curl_native::available()`
//!   reports whether this machine has them installed; fixtures skip with a printed
//!   message when it does not, so a checkout without `elephc native add curl` still runs
//!   the rest of the suite.

mod callbacks;
mod constants;
mod easy_ca;
mod easy_handle;
mod easy_http;
mod easy_options;
mod easy_tls;
mod eval;
mod h2_push_fixture;
mod http_fixture;
mod monitoring;
mod read_callback_php86;
mod multi;
mod multipart;
mod php_src_behaviour;
mod share;
mod size_delivered_php86;
mod streams;
mod tls_fixture;

//! Purpose:
//! Target-aware lowerings for the internal `__elephc_curl_*` builtins. Each one
//! marshals its operands into the C argument registers the matching `__rt_curl_*` runtime
//! helper expects, publishes the `elephc_curl` bridge pointers, and calls the helper.
//!
//! Called from:
//! - `crate::lower_inst::runtime_functions::group_13`.
//!
//! Key details:
//! - THE DIVISION OF LABOUR IS DELIBERATE. Everything that needs a stack frame, a
//!   fail-closed branch, or a return-width fix-up lives in the runtime helper
//!   (`codegen_support::runtime::curl`), written once per target; these lowerings only
//!   move operands into registers. That is why there is no per-target assembly here
//!   beyond the register names the shared helpers below resolve.
//! - EVERY LOWERING PUBLISHES ALL BRIDGE POINTERS before calling, exactly like the
//!   crypto family. See `codegen_support::curl` for why the publication is unconditional
//!   rather than per-entry-point.
//! - THE HANDLE OPERAND IS ALWAYS A BOXED MIXED CELL, because the prelude reads it out of
//!   `CurlHandle::$__elephc_handle` (a `mixed` property). `load_stream_fd_to_result`
//!   unboxes it and raises PHP's TypeError for anything that is not a resource, which is
//!   the same guard `hash_update`/`hash_final` use for their context argument.

pub mod callbacks;
pub mod easy_body;
pub mod easy_errno;
pub mod easy_error;
pub mod easy_getinfo;
pub mod easy_init;
pub mod easy_perform;
pub mod easy_setopt;
pub mod easy_setopt_slist;
pub mod lifecycle;
pub mod mime;
pub mod multi;
pub mod option_kind;
pub mod share;
pub mod shared;
pub mod str_op;
pub mod warn_option;
pub mod version;

pub use easy_body::lower_curl_easy_body;
pub use callbacks::{lower_curl_adapter_addr, lower_curl_easy_set_callback};
pub use easy_errno::lower_curl_easy_errno;
pub use easy_error::lower_curl_easy_error;
pub use easy_getinfo::{lower_curl_easy_getinfo_double, lower_curl_easy_getinfo_long};
pub use easy_init::{lower_curl_easy_from_id, lower_curl_easy_init};
pub use easy_perform::lower_curl_easy_perform;
pub use easy_setopt::{
    lower_curl_easy_setopt_long, lower_curl_easy_setopt_null, lower_curl_easy_setopt_str,
};
pub use easy_setopt_slist::lower_curl_easy_setopt_slist;
pub use lifecycle::{
    lower_curl_easy_copy, lower_curl_easy_pause, lower_curl_easy_reset, lower_curl_easy_upkeep,
    lower_curl_strerror,
};
pub use mime::{
    lower_curl_mime_abort, lower_curl_mime_add_part, lower_curl_mime_new,
    lower_curl_mime_part_field, lower_curl_mime_post,
};
pub use multi::{
    lower_curl_easy_id, lower_curl_multi_add, lower_curl_multi_errno, lower_curl_multi_exec,
    lower_curl_multi_info_read, lower_curl_multi_init, lower_curl_multi_remove,
    lower_curl_multi_select, lower_curl_multi_setopt, lower_curl_multi_strerror,
};
pub use option_kind::lower_curl_option_kind;
pub use share::{
    lower_curl_easy_set_share, lower_curl_share_errno, lower_curl_share_init,
    lower_curl_share_init_persistent, lower_curl_share_setopt, lower_curl_share_strerror,
};
pub use str_op::lower_curl_easy_str_op;
pub use version::lower_curl_version;
pub use warn_option::{
    lower_curl_multi_setopt_unsupported_warning, lower_curl_setopt_unsupported_warning,
};

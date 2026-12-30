//! Purpose:
//! Owns eval-local resource storage backed by host file handles, directory
//! snapshots, stream contexts, and hash contexts. Runtime Mixed cells only carry
//! a numeric resource id.
//!
//! Called from:
//! - `crate::context::ElephcEvalContext` stream-resource accessors.
//! - `crate::interpreter::builtins::filesystem` stream builtin helpers.
//!
//! Key details:
//! - Resource ids here are runtime PAYLOADS, drawn from a namespace disjoint from
//!   every payload the compiled host program can produce (see
//!   `EVAL_RESOURCE_PAYLOAD_BASE`). The PHP display id is a SEPARATE number minted
//!   by the runtime resource-id registry; it is not `payload + 1` and cannot be
//!   converted back into a payload.
//! - Resource handles are process-local to eval and are not visible across the C ABI.

pub(crate) use elephc_memoir::resource_payload::{
    EVAL_DEFAULT_CONTEXT_PAYLOAD, EVAL_RESOURCE_PAYLOAD_BASE,
};
use elephc_memoir::resource_payload::reserve_eval_resource_payload;

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::stream_wrappers;
use crate::value::RuntimeCellHandle;
use elephc_memoir::runtime_leases::RuntimeAddressLeaseRegistry;
use elephc_memoir::runtime_owners::RuntimeOwnerSlot;

#[cfg(feature = "curl")]
mod curl;
mod file_process_opening;
mod operations;
mod owners;
mod resource_registration;
mod sockets;
mod storage;
mod types;

use types::*;
pub(crate) use types::EvalHashContext;

/// Re-exported for `crate::interpreter::builtins::curl::callbacks`, the one caller outside
/// this module that has to NAME a callback slot's state (to install, clear, or copy one).
/// Every other curl field on `EvalStreamResources` stays private behind an accessor because
/// nothing outside needs its type.
#[cfg(feature = "curl")]
pub(crate) use types::EvalCurlCallbackSlot;

/// Eval-owned table of local file streams keyed by runtime resource payload.
#[derive(Default)]
pub(crate) struct EvalStreamResources {
    chunk_sizes: HashMap<i64, i64>,
    default_directory: RuntimeOwnerSlot,
    default_stream_context: Option<i64>,
    disabled_builtin_stream_wrappers: HashSet<String>,
    directories: HashMap<i64, EvalDirectoryStream>,
    filter_resources: HashSet<i64>,
    hash_contexts: HashMap<i64, EvalHashContext>,
    // Analogous to `hash_contexts`: PHP 8's `curl_init()` returns a `CurlHandle` OBJECT,
    // not a resource, so it is keyed from the shared payload allocator,
    // consumes no PHP resource id, and is freed only here — see
    // `crate::interpreter::builtins::curl`'s module doc for the full argument and
    // `EvalCurlEasyHandle`'s own doc for the PHP-layer mirror fields it carries.
    #[cfg(feature = "curl")]
    curl_easy_handles: HashMap<i64, EvalCurlEasyHandle>,
    // The multi and share tables share the payload namespace with `curl_easy_handles`
    // and all other eval-owned resources, which is what makes a table key alone enough to
    // TYPE a curl handle: an easy key can never also be a multi key, so
    // `curl_multi_add_handle($mh, $ch)` distinguishes its two arguments purely by which
    // table each key resolves in — the eval counterpart of AOT's `instanceof CurlHandle`
    // guards. See `crate::stream_resources::curl` for the accessors.
    #[cfg(feature = "curl")]
    curl_multi_handles: HashMap<i64, EvalCurlMultiHandle>,
    #[cfg(feature = "curl")]
    curl_share_handles: HashMap<i64, EvalCurlShareHandle>,
    process_children: HashMap<i64, Child>,
    resource_types: HashMap<i64, &'static str>,
    socket_listeners: HashMap<i64, TcpListener>,
    socket_names: HashMap<i64, EvalSocketNames>,
    stream_contexts: HashMap<i64, EvalStreamContext>,
    streams: HashMap<i64, EvalFileStream>,
    user_stream_wrapper_classes: HashMap<String, String>,
    user_stream_wrappers: Vec<String>,
    user_wrapper_directories: HashMap<i64, EvalUserWrapperDirectory>,
    user_wrapper_streams: HashMap<i64, EvalUserWrapperStream>,
    active_wrapper_operations: RuntimeAddressLeaseRegistry,
}

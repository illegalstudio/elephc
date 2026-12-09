//! Purpose:
//! Groups eval implementations for PHP-visible builtins and related helpers.
//! Submodules are organized by builtin domain while this module re-exports the
//! callable surface expected by the core interpreter.
//!
//! Called from:
//! - `crate::interpreter::eval_call()` and positional builtin dispatch paths.
//!
//! Key details:
//! - Builtin modules are children of `interpreter`, so they can reuse core EvalIR
//!   execution helpers without widening crate-level visibility.
//! - Runtime value creation and PHP coercions still flow through `RuntimeValueOps`.

#[macro_use]
mod macros;

mod array;
mod class_metadata;
pub(super) mod collection_builder;
mod core;
#[cfg(feature = "curl")]
mod curl;
mod fileinfo;
mod pgsql;
mod host_prelude;
mod runtime_bridge;
mod filter;
mod filesystem;
mod formatting;
mod gmp;
mod sodium;
mod hooks;
mod json;
mod locale;
mod math;
mod network_env;
mod pcntl;
mod raw_memory;
mod random;
mod ref_targets;
mod regex;
mod registry;
mod scalars;
mod spec;
mod string;
mod symbols;
mod time;
mod types;
mod tidy;
mod ftp;
mod readline;
mod xml;
mod tokenizer;

pub(super) use array::*;
pub(super) use class_metadata::*;
pub(super) use core::*;
#[cfg(feature = "curl")]
pub(super) use curl::*;
pub(super) use host_prelude::*;
pub(super) use runtime_bridge::*;
pub(super) use filter::*;
pub(super) use filesystem::*;
#[cfg(not(test))]
pub(crate) use filesystem::{retire_eval_resource, shutdown_default_directory};
pub(super) use formatting::*;
pub(super) use gmp::*;
pub(super) use sodium::*;
pub(super) use json::*;
pub(super) use locale::*;
pub(super) use math::*;
pub(super) use network_env::*;
pub(super) use pcntl::*;
pub(super) use raw_memory::*;
pub(super) use random::*;
pub(super) use ref_targets::*;
pub(super) use regex::*;
pub(super) use registry::*;
pub(super) use scalars::*;
pub(super) use string::*;
pub(super) use symbols::*;
pub(super) use time::*;
pub(super) use tidy::*;
pub(super) use ftp::*;
pub(super) use readline::*;
pub(super) use xml::*;
pub(super) use tokenizer::*;
pub(super) use types::*;

//! Purpose:
//! Collects callable and class-like runtime metadata required by emitted EIR assembly.
//!
//! Called from:
//! - `super::finalize_user_asm()` before runtime data emission.
//!
//! Key details:
//! - Separates callable metadata, class reachability, static-member references, and dynamic references.

pub mod callables;
pub mod classes;
pub mod dynamic_references;
pub mod native_references;
pub mod static_members;

use super::function_variants;
use crate::emit::Emitter;
use elephc_core::intrinsics::IntrinsicCall;
use elephc_ir::{Function, Immediate, Module, Op, ValueDef};
use elephc_chopper::syntax::names::{method_symbol, php_symbol_key, static_method_symbol};
use elephc_types::{ClassInfo, FunctionSig, InterfaceInfo, PhpType};
use std::collections::{HashMap, HashSet};

pub use callables::*;
pub use classes::*;
pub use dynamic_references::*;
pub use static_members::*;

pub use native_references::emit_native_reference_metadata;

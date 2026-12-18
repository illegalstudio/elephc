//! Purpose:
//! Collects memory lifetime operations for callable descriptors.
//!
//! Called from:
//! - Compiler runtime orchestration and focused memory integration tests.
//!
//! Key details:
//! - Runs inside the compiler and emits target assembly only.

pub mod descriptor_release;
pub use descriptor_release::emit_callable_descriptor_release;

pub mod argument_owners;
pub mod callback_environment;
pub mod invoke_owned_args;
pub mod invoker_frame;
pub mod invoker_exit;

pub mod storage;
pub mod layout;
pub mod projection;
pub mod argument_storage;
pub mod capture_copy;

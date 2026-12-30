//! Purpose:
//! Defines the stack layout constants for EIR exception-handler slots.
//! Keeps try/catch frame offsets available to codegen and runtime emitters.
//!
//! Called from:
//! - `crate::codegen::frame` when reserving handler slots.
//! - `crate::codegen::lower_inst` when writing handler metadata.
//!
//! Key details:
//! - Offsets must stay synchronized with the runtime exception handler ABI.
//! - Every internal boundary pairs `_setjmp` with `_longjmp`, without saving signal masks.


/// Size of the pre-allocated try handler slot.
pub const TRY_HANDLER_SLOT_SIZE: usize = 224;

/// Offset within the try handler slot for the diagnostic depth field.
pub const TRY_HANDLER_DIAG_DEPTH_OFFSET: usize = 16;

/// Offset within the try handler slot for the `jmp_buf` field.
pub const TRY_HANDLER_JMP_BUF_OFFSET: usize = 24;

/// Bytes in an owned-value cleanup activation, including its standard three-word prefix.
pub const EXCEPTION_GUARD_SLOT_SIZE: usize = 32;

/// Offset of the pure owner visitor in extended PHP and call-operand activation records.
pub const ACTIVATION_OWNER_VISITOR_OFFSET: usize = 40;

pub use elephc_core::abi_consts::EXCEPTION_GUARD_OWNER_OFFSET;


//! Purpose:
//! Defines the host assembly and ABI operations required by memory emitters.
//!
//! Called from:
//! - The elephc compiler memory subsystem.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

/// EIR GC metric selectors supplied without a dependency on the compiler IR.
#[derive(Clone, Copy)]
pub struct GcStatusSelectors {
    /// Stable EIR selector for this runtime metric.
    pub application_time: i64,
    /// Stable EIR selector for this runtime metric.
    pub collected: i64,
    /// Stable EIR selector for this runtime metric.
    pub collector_time: i64,
    /// Stable EIR selector for this runtime metric.
    pub destructor_time: i64,
    /// Stable EIR selector for this runtime metric.
    pub free_time: i64,
    /// Stable EIR selector for this runtime metric.
    pub protected: i64,
    /// Stable EIR selector for this runtime metric.
    pub roots: i64,
    /// Stable EIR selector for this runtime metric.
    pub running: i64,
    /// Stable EIR selector for this runtime metric.
    pub runs: i64,
}

mod output;
mod target;
mod context;
pub use output::AssemblyEmitter;
pub use target::TargetAbi;
pub use context::MemoryContext;

/// Composes output, target ABI and memory-context capabilities for complete emitters.
pub trait Emitter: AssemblyEmitter + TargetAbi + MemoryContext {}

impl<T: AssemblyEmitter + TargetAbi + MemoryContext> Emitter for T {}

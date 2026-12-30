//! Purpose:
//! Binds the Linux `pcntl_setcpuaffinity` contract to its typed PCNTL EIR operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The checker keeps the CPU mask as a non-empty indexed integer array.

builtin! {
    contract: "pcntl_setcpuaffinity",
    check: super::pcntl_linux_support::check_setcpuaffinity,
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::SetCpuAffinity,
    ),
}

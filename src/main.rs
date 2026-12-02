//! Purpose:
//! Provides the binary entry point for the compiler and native dependency commands.
//! Hands the process arguments to the library's command dispatch.
//!
//! Called from:
//! - The operating system when running the `elephc` executable.
//!
//! Key details:
//! - Declares no modules: the compiler lives in the `elephc` library, so the binary
//!   is only linked, never a second compilation of the module tree.

/// A compile is a few hundred million short-lived strings and types, and the system allocator
/// was the largest single cost after copying them: 15% of the samples of a Symfony build.
#[cfg(not(feature = "mem-stats"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// `--features mem-stats` wraps the allocator in a live-byte counter for `ELEPHC_MEM_STATS=1`.
#[cfg(feature = "mem-stats")]
#[global_allocator]
static ALLOCATOR: elephc::mem_stats::counting::CountingAlloc =
    elephc::mem_stats::counting::CountingAlloc(mimalloc::MiMalloc);

extern "C" {
    /// mimalloc: returns freed pages to the operating system (`force` also collects other threads).
    fn mi_collect(force: bool);
}

/// Entry point for the `elephc` binary.
///
/// Runs [`elephc::entry::run`] on the stack established by
/// [`elephc::compiler_stack::with_compiler_stack`].
fn main() {
    elephc::mem_stats::set_purge_hook(|| unsafe { mi_collect(true) });
    elephc::compiler_stack::with_compiler_stack(elephc::entry::run)
}

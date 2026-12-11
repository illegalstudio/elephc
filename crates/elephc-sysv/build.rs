//! Purpose: compile the host message queue ABI adapter.
//! Called from: Cargo during bridge builds.
//! Key details: iOS never links host IPC symbols.

/// Uses the target SDK's message queue layouts and Darwin symbol aliases.
fn main() {
    println!("cargo:rerun-if-changed=src/message.c");
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux" | "macos")
    ) {
        cc::Build::new()
            .file("src/message.c")
            .compile("sysv_message");
    }
}

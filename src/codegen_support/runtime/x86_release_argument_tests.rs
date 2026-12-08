//! Purpose:
//! A source-level audit of the x86_64 calling convention for the runtime release helpers.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`runtime::x86_release_argument_tests`).
//!
//! Key details:
//! - `__rt_decref_any`, `__rt_decref_mixed`, `__rt_decref_array`, `__rt_decref_hash`,
//!   `__rt_heap_free` and `__rt_heap_free_safe` read their pointer from `rax` on x86_64 (the
//!   value-register convention), not from the System V first-argument register `rdi`.
//! - Porting an AArch64 sequence from `x0` to `rdi` compiles and links, and the heap-window
//!   guard then rejects the wrong pointer silently, so the object is leaked instead of released.
//!   That is exactly how the streams branch shipped nineteen such sites.
//! - The scan is deliberately conservative: any intervening call (which redefines `rax` with its
//!   return value), any unrelated helper invocation, or any `rax` load ends the search, so only a
//!   data move straight into `rdi` immediately before the release is reported.

use std::path::{Path, PathBuf};

/// The release helpers whose x86_64 argument is `rax`.
const VALUE_REGISTER_RELEASES: &[&str] = &[
    "__rt_decref_any",
    "__rt_decref_mixed",
    "__rt_decref_array",
    "__rt_decref_hash",
    "__rt_heap_free",
    "__rt_heap_free_safe",
];

/// Recursively collects every production `.rs` file under `root`.
fn rust_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
            if name == "tests" {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
            if name.ends_with("_tests.rs") || name == "tests.rs" {
                continue;
            }
            out.push(path);
        }
    }
}

/// Returns the release helper a line calls, if it calls one.
///
/// Test assertions that merely spell the symbol inside `contains("…")` are not calls, so the
/// match requires the `call <helper>` instruction form or an `emit_call_label(emitter, …)`.
fn called_release(line: &str) -> Option<&'static str> {
    VALUE_REGISTER_RELEASES.iter().copied().find(|helper| {
        line.contains(&format!("call {helper}"))
            || line.contains(&format!("emit_call_label(emitter, \"{helper}\")"))
    })
}

/// Returns whether the line emits an x86_64 instruction starting with `opcode`.
fn emits(line: &str, opcode: &str) -> bool {
    line.trim_start().starts_with(opcode) || line.contains(&format!("\"{opcode}"))
}

/// Returns whether the line defines the value register `rax` for the following call.
fn defines_value_register(line: &str) -> bool {
    emits(line, "mov rax,")
        || emits(line, "mov eax,")
        || emits(line, "lea rax,")
        || emits(line, "xor eax,")
        || emits(line, "pop rax")
        || line.contains("emit_symbol_address(emitter, \"rax\"")
        || line.contains("emit_load_symbol_to_reg(emitter, \"rax\"")
}

/// Returns whether the line moves a DATA value into the System V first-argument register.
fn defines_argument_register(line: &str) -> bool {
    emits(line, "mov rdi,")
        || emits(line, "mov edi,")
        || emits(line, "lea rdi,")
        || emits(line, "xor edi,")
        || emits(line, "pop rdi")
}

/// Returns whether the line calls anything, which redefines `rax` with its result.
fn is_call(line: &str) -> bool {
    line.contains("\"call ") || line.contains("\"bl ") || line.contains("emit_call_label(")
}

/// Returns whether the line runs an unrelated helper, leaving the release pointer unknown.
fn is_other_helper(line: &str) -> bool {
    line.contains("emit_")
        && !line.contains("emit_symbol_address")
        && !line.contains("emit_load_symbol_to_reg")
}

/// Fails when an x86_64 release call takes its pointer from `rdi` instead of `rax`.
#[test]
fn x86_64_release_helpers_read_their_pointer_from_rax() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&manifest.join("src"), &mut files);
    assert!(!files.is_empty(), "no sources found under src/");

    let mut offenders = Vec::new();
    for path in files {
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let Some(helper) = called_release(line) else {
                continue;
            };
            for previous in lines[..index].iter().rev().take(8) {
                if defines_value_register(previous) || is_call(previous) || is_other_helper(previous)
                {
                    break;
                }
                if defines_argument_register(previous) {
                    offenders.push(format!(
                        "{}:{}: {} takes its pointer from rdi, but the x86_64 helper reads rax",
                        path.display(),
                        index + 1,
                        helper
                    ));
                    break;
                }
            }
        }
    }

    assert!(
        offenders.is_empty(),
        "x86_64 release helpers must receive their pointer in rax:\n{}",
        offenders.join("\n")
    );
}

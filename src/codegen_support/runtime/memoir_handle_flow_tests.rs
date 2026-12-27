//! Purpose: verify native handle provenance in real runtime assembly.
//! Called from: the runtime emitter tests for every supported ABI.
//! Key details: model the descriptor success and bad-fd edges independently.

use crate::codegen_support::{emit::Emitter, platform::Target};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Handle,
    Table,
}

/// Normalize a temporary stack operand relative to the frame at adoption.
fn location(operand: &str, sp: i32) -> String {
    let operand = operand.replace("QWORD PTR", "").replace([' ', '#', ','], "");
    if let Some(offset) = operand
        .strip_prefix("[rsp")
        .or_else(|| operand.strip_prefix("[sp"))
        .and_then(|s| s.strip_suffix(']'))
    {
        let offset = if offset.is_empty() {
            0
        } else {
            offset.parse().unwrap()
        };
        return format!("stack{}", sp + offset);
    }
    operand
}

/// Track one open through the descriptor call and the selected outgoing edge.
fn follows(lines: &[String], open: &str, descriptor: &str, close: &str, failure: bool, x86: bool) -> bool {
    let (result, arg) = if x86 { ("rax", "rdi") } else { ("x0", "x0") };
    let mut values = HashMap::new();
    let mut sp = 0;
    let mut started = false;
    let mut queried = false;
    let mut branched = false;
    let mut pc = 0;
    while let Some(line) = lines.get(pc) {
        pc += 1;
        let (op, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        if matches!(op, "bl" | "call") {
            let name = rest.trim_start_matches('_').trim_end_matches("@PLT");
            if !started {
                if name == open {
                    started = true;
                    values.insert(result.to_owned(), Value::Handle);
                }
                continue;
            }
            if name == descriptor || name == close {
                if values.get(arg) != Some(&Value::Handle) {
                    return false;
                }
                if name == close {
                    return failure && branched;
                }
                queried = true;
                values.retain(|k, _| k.starts_with("stack"));
            } else if name == "rt_fd_slot_grow" {
                // This internal helper preserves the handle scratch register.
                values.insert(result.to_owned(), Value::Table);
            } else {
                return false;
            }
            continue;
        }
        if !started {
            continue;
        }
        if matches!(op, "b.lt" | "js") && rest.contains("bad_fd") {
            if !queried || branched {
                return false;
            }
            branched = true;
            if failure {
                let Some(i) = lines[pc..].iter().position(|l| l.strip_suffix(':') == Some(rest)) else {
                    return false;
                };
                pc += i + 1;
            }
            continue;
        }
        // Follow the fast unlink edge to its local numeric label.
        if matches!(op, "jmp" | "b") {
            if let Some(label) = rest.strip_suffix('f') {
                let Some(i) = lines[pc..]
                    .iter()
                    .position(|l| l.strip_suffix(':') == Some(label))
                else {
                    return false;
                };
                pc += i + 1;
                continue;
            }
        }
        if matches!(op, "ret" | "jmp" | "b") {
            return false;
        }
        if op == "push" {
            sp -= 8;
            continue;
        }
        if op == "pop" {
            values.remove(rest);
            sp += 8;
            continue;
        }
        let Some((a, b)) = rest.split_once(',') else {
            continue;
        };
        if matches!(op, "sub" | "add") && matches!(a, "sp" | "rsp") {
            let Ok(delta) = b
                .rsplit(',')
                .next()
                .unwrap()
                .trim()
                .trim_start_matches('#')
                .parse::<i32>()
            else {
                return false;
            };
            sp += if op == "sub" { -delta } else { delta };
            continue;
        }
        let (dst, src) = if op == "str" { (b, a) } else { (a, b) };
        let dst = location(dst, sp);
        let src = location(src, sp);
        if matches!(op, "mov" | "ldr" | "str") {
            if let Some(base) = dst.strip_prefix('[').and_then(|d| d.strip_suffix(']')) {
                if values.get(base) == Some(&Value::Table) {
                    return !failure && branched && sp == 0 && values.get(&src) == Some(&Value::Handle);
                }
            }
            let value = values.get(&src).copied();
            values.remove(&dst);
            if let Some(v) = value {
                values.insert(dst, v);
            }
        } else if !matches!(op, "cmp" | "test" | "cbz" | "cbnz") {
            values.remove(&dst);
        }
    }
    false
}

/// Both branches must use the original handle, even across a temporary call frame.
#[test]
fn memoir_flow_handles() {
    for target in [
        "linux-x86_64",
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
    ] {
        let x86 = target.ends_with("x86_64");
        for (open, descriptor, close) in [("popen", "fileno", "pclose"), ("opendir", "dirfd", "closedir")] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            if open == "popen" {
                super::io::emit_popen(&mut emitter, false)
            } else {
                super::io::emit_opendir(&mut emitter)
            }
            let asm = emitter.output();
            let lines: Vec<_> = asm
                .lines()
                .map(|l| l.split("//").next().unwrap().trim().replace('\t', " "))
                .collect();
            for failure in [false, true] {
                let valid = |code: &[String]| follows(code, open, descriptor, close, failure, x86);
                assert!(valid(&lines), "{target} {open} failure={failure}\n{asm}");
                let mut broken = lines.clone();
                let call = broken
                    .iter()
                    .position(|l| {
                        l.contains(if failure { close } else { "__rt_fd_slot_grow" })
                            && (l.starts_with("bl ") || l.starts_with("call "))
                    })
                    .unwrap();
                // Corrupt just the reload. Keep all calls and branch labels intact.
                let reload = broken[..call]
                    .iter()
                    .rposition(|line| {
                        if x86 {
                            line.starts_with(if failure {
                                "mov rdi,"
                            } else if open == "popen" {
                                "mov r11,"
                            } else {
                                "mov r9,"
                            }) && line.contains("[rsp")
                        } else {
                            line.starts_with(if failure {
                                "ldr x0,"
                            } else if open == "popen" {
                                "ldr x11,"
                            } else {
                                "ldr x10,"
                            }) && line.contains("[sp")
                        }
                    })
                    .unwrap();
                let (reg, _) = broken[reload].split_once(',').unwrap();
                broken[reload] = format!(
                    "{reg}, {}",
                    if x86 {
                        "QWORD PTR [rsp + 512]"
                    } else {
                        "[sp, #512]"
                    }
                );
                assert!(!valid(&broken));
            }
        }
    }
}

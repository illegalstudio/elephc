//! Purpose: verify native handle provenance in real runtime assembly.
//! Called from: the runtime emitter tests for every supported ABI.
//! Key details: model the descriptor success and bad-fd edges independently.

use crate::codegen_support::{emit::Emitter, platform::Target};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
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
    let mut pending = vec![(0usize, 0i32, false, false, false, BTreeMap::new())];
    let mut seen = HashSet::new();
    let mut reached = false;
    while let Some((mut pc, mut sp, mut started, mut queried, mut branched, mut values)) = pending.pop() {
        loop {
            if seen.len() > 4096 {
                return false;
            }
            if !seen.insert((pc, sp, started, queried, branched, values.clone())) {
                break;
            }
            let Some(line) = lines.get(pc) else {
                return false;
            };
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
                        if !failure || !branched || sp != 0 {
                            return false;
                        }
                        reached = true;
                        break;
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
            // Explore both unlink paths, including the backward search loop.
            if branched && (op.starts_with('j') || op.starts_with("b.") || matches!(op, "b" | "cbz" | "cbnz"))
            {
                let operand = rest.rsplit(',').next().unwrap().trim();
                let target = if let Some(label) = operand.strip_suffix('f') {
                    lines[pc..]
                        .iter()
                        .position(|l| l.strip_suffix(':') == Some(label))
                        .map(|i| pc + i + 1)
                } else if let Some(label) = operand.strip_suffix('b') {
                    lines[..pc]
                        .iter()
                        .rposition(|l| l.strip_suffix(':') == Some(label))
                        .map(|i| i + 1)
                } else {
                    None
                };
                let Some(target) = target else { return false };
                if matches!(op, "jmp" | "b") {
                    pc = target;
                } else {
                    pending.push((target, sp, started, queried, branched, values.clone()));
                }
                continue;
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
                        if failure || !branched || sp != 0 || values.get(&src) != Some(&Value::Handle) {
                            return false;
                        }
                        reached = true;
                        break;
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
    }
    reached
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
                if failure {
                    let mut slow = lines.clone();
                    let entry = slow[..call].iter().rposition(|l| l == "961:").unwrap();
                    slow.insert(
                        entry + 1,
                        if x86 {
                            "mov QWORD PTR [rsp], rsi"
                        } else if open == "popen" {
                            "str x2, [sp, #64]"
                        } else {
                            "str x2, [sp, #32]"
                        }
                        .to_owned(),
                    );
                    assert!(!valid(&slow), "missed slow-path corruption on {target}");
                }
            }
        }
    }
}

/// Require an uninterrupted data dependency at a native ownership boundary.
fn sequence(lines: &[String], expected: &[&str]) -> bool {
    lines.windows(expected.len()).any(|window| window == expected)
}

/// Verify that a FILE pointer is removed from the descriptor table before libc receives it.
fn takes_popen(lines: &[String], x86: bool) -> bool {
    let transfer: &[&str] = if x86 {
        &[
            "mov r10, QWORD PTR [r9]",
            "mov QWORD PTR [r9], 0",
            "test r10, r10",
            "jz __rt_pclose_plain_x86",
            "mov rdi, r10",
            "call pclose",
        ]
    } else {
        &[
            "ldr x10, [x9]",
            "str xzr, [x9]",
            "cbz x10, __rt_pclose_plain",
            "mov x0, x10",
            "bl pclose",
        ]
    };
    sequence(lines, transfer) && lines.iter().filter(|l| l.ends_with(" pclose")).count() == 1
}

/// Check mapping provenance, publication of the mapping length and both unmap guards.
fn fiber_mapping(lines: &[String], x86: bool) -> bool {
    (if x86 {
        sequence(
            lines,
            &[
                "call mmap",
                "cmp rax, -1",
                "je __rt_fiber_alloc_stack_fail",
                "mov r14, rax",
                "mov rdi, r14",
            ],
        ) && sequence(
            lines,
            &[
                "call mprotect",
                "lea rdx, [r14 + r13]",
                "and rdx, -16",
                "mov rax, r14",
                "mov rcx, r13",
            ],
        ) && sequence(
            lines,
            &[
                "test rdi, rdi",
                "jz __rt_fiber_free_stack_done",
                "test rsi, rsi",
                "jz __rt_fiber_free_stack_done",
                "push rbp",
                "mov rbp, rsp",
                "call munmap",
            ],
        )
    } else {
        sequence(
            lines,
            &[
                "bl mmap",
                "cmn x0, #1",
                "b.eq __rt_fiber_alloc_stack_fail",
                "mov x21, x0",
            ],
        ) && sequence(
            lines,
            &[
                "bl mprotect",
                "add x1, x21, x20",
                "and x1, x1, #-16",
                "mov x0, x21",
                "mov x2, x20",
            ],
        ) && sequence(
            lines,
            &[
                "cbz x0, __rt_fiber_free_stack_done",
                "cbz x1, __rt_fiber_free_stack_done",
                "stp x29, x30, [sp, #-16]!",
                "bl munmap",
            ],
        )
    }) && lines.iter().filter(|l| l.ends_with(" munmap")).count() == 1
}

/// Mutate release, publication and mapping independently on every target.
#[test]
fn memoir_native_retirements() {
    for name in [
        "linux-x86_64",
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
    ] {
        let x86 = name.ends_with("x86_64");
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        super::io::emit_pclose(&mut emitter);
        elephc_memoir::stacks::emit_fiber_alloc_stack(&mut emitter);
        elephc_memoir::stacks::emit_fiber_free_stack(&mut emitter);
        let asm = emitter.output();
        let lines: Vec<_> = asm
            .lines()
            .map(|l| {
                l.split("//")
                    .next()
                    .unwrap()
                    .trim()
                    .replace('\t', " ")
                    .replace("bl _", "bl ")
            })
            .filter(|l| !l.is_empty())
            .collect();
        assert!(takes_popen(&lines, x86), "{name} {asm}");
        assert!(fiber_mapping(&lines, x86), "{name} {asm}");
        for (index, line) in lines.iter().enumerate() {
            let take =
                line == if x86 {
                    "mov QWORD PTR [r9], 0"
                } else {
                    "str xzr, [x9]"
                } && lines
                    .get(index + 1)
                    .is_some_and(|s| s == "test r10, r10" || s == "cbz x10, __rt_pclose_plain");
            if take || line.ends_with(" munmap") || line.ends_with(" mprotect") || line.ends_with(" mmap") {
                let mut broken = lines.clone();
                broken[index] = "nop".into();
                assert!(
                    !(takes_popen(&broken, x86) && fiber_mapping(&broken, x86)),
                    "{name} {line}"
                );
            }
        }
    }
}

/// Execute the shared COW path while checking all three early exits still return the input.
fn cow_flow(lines: &[String], x86: bool) -> bool {
    let (arg, result) = if x86 { ("rdi", "rax") } else { ("x0", "x0") };
    let mut values = BTreeMap::from([(arg.to_string(), "original")]);
    let mut phase = 0;
    let mut guards = 0;
    for line in lines {
        let (op, rest) = line.split_once(' ').unwrap_or((line, ""));
        match op {
            "mov" | "str" | "ldr" => {
                let Some((a, b)) = rest.split_once(", ") else {
                    return false;
                };
                let (dst, src) = if op == "str" { (b, a) } else { (a, b) };
                let v = values.get(&location(src, 0)).copied().unwrap_or("other");
                values.insert(location(dst, 0), v);
            }
            "je" | "jbe" | "cbz" | "b.eq" | "b.ls" => {
                if phase != 0
                    || !rest.ends_with("__rt_array_ensure_unique_done")
                    || values.get(result) != Some(&"original")
                {
                    return false;
                }
                guards += 1;
            }
            "call" | "bl" => {
                match (phase, rest) {
                    (0, "__rt_array_clone_shallow")
                        if guards == 3 && values.get(arg) == Some(&"original") =>
                    {
                        values.remove(arg);
                        values.insert(result.into(), "clone");
                    }
                    (1, "__rt_decref_array") if values.get(result) == Some(&"original") => {
                        values.remove(result);
                    }
                    _ => return false,
                }
                phase += 1;
            }
            "ret" => return phase == 2 && values.get(result) == Some(&"clone"),
            _ if op.starts_with('j') || op.starts_with("b.") || op == "b" => return false,
            _ => {}
        }
    }
    false
}

/// Compare ownership milestones independently of ABI-specific instruction scheduling.
fn ordered_calls(lines: &[String], expected: &[&str]) -> bool {
    lines
        .iter()
        .filter_map(|s| s.strip_prefix("call ").or_else(|| s.strip_prefix("bl ")))
        .filter(|s| expected.contains(s))
        .eq(expected.iter().copied())
}

/// Damage each required call in the emitted assembly and verify both omission and duplication fail.
#[test]
fn memoir_cow_gc_mutations() {
    for target in [
        "linux-x86_64",
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
    ] {
        let x86 = target.ends_with("x86_64");
        for (emit, calls) in [
            (
                super::arrays::emit_array_ensure_unique as fn(&mut Emitter),
                &["__rt_array_clone_shallow", "__rt_decref_array"][..],
            ),
            (
                super::arrays::emit_array_clone_shallow as fn(&mut Emitter),
                &[
                    "__rt_array_new",
                    "__rt_str_persist",
                    "__rt_reference_array_copy",
                    "__rt_incref",
                ][..],
            ),
            (
                super::arrays::emit_gc_collect_cycles as fn(&mut Emitter),
                &[
                    "__rt_gc_collector_begin",
                    "__rt_gc_prepare_candidates",
                    "__rt_gc_mark_reachable",
                    "__rt_gc_destructors",
                    "__rt_gc_weak_observers",
                    "__rt_gc_unpin_reachable",
                    "__rt_gc_free_begin",
                    "__rt_gc_finish_candidates",
                    "__rt_gc_drop_pins",
                    "__rt_gc_collector_end",
                ][..],
            ),
        ] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit(&mut emitter);
            let asm = emitter.output();
            let lines = asm
                .lines()
                .map(|l| l.split("//").next().unwrap().trim().replace('\t', " "))
                .collect::<Vec<_>>();
            let check =
                |code: &[String]| ordered_calls(code, calls) && (calls.len() != 2 || cow_flow(code, x86));
            assert!(
                check(&lines),
                "{target} {calls:?} {:?}",
                lines
                    .iter()
                    .filter(|s| calls.len() == 2 || s.starts_with("call ") || s.starts_with("bl "))
                    .collect::<Vec<_>>()
            );
            for call in calls {
                let i = lines
                    .iter()
                    .position(|s| s.ends_with(call) && (s.starts_with("call ") || s.starts_with("bl ")))
                    .unwrap();
                let mut broken = lines.clone();
                broken.remove(i);
                assert!(!check(&broken));
                let mut twice = lines.clone();
                twice.insert(i, lines[i].clone());
                assert!(!check(&twice));
            }
            if calls.len() == 2 {
                let mut wrong = lines.clone();
                let i = wrong
                    .iter()
                    .position(|s| s.ends_with("__rt_decref_array"))
                    .unwrap();
                wrong[i - 1] = wrong[i + 1].clone();
                assert!(!check(&wrong));
            }
        }
    }
}

/// Normalized ownership operations for both Linux and Darwin backends.
#[derive(Debug)]
enum Step<'a> {
    Call(&'a str),
    Jump(&'a str, bool),
    Stack(i32),
    Leave,
    Return,
    Other,
}

/// Decode explicit branch targets, frame operations and calls independently of register syntax.
fn decode(line: &str) -> Step<'_> {
    let (op, args) = line.split_once(' ').unwrap_or((line, ""));
    let target = args.split_whitespace().last().unwrap_or("");
    match op {
        "bl" | "call" => Step::Call(target),
        "b" | "jmp" => Step::Jump(target, false),
        "cbz" | "cbnz" | "tbz" | "tbnz" => Step::Jump(target, true),
        _ if op.starts_with("b.") || op.starts_with('j') => Step::Jump(target, true),
        "push" => Step::Stack(8),
        "pop" => Step::Stack(-8),
        "sub" | "add" if args.starts_with("rsp,") || args.starts_with("sp,") => {
            let n = target.trim_start_matches('#').parse::<i32>().unwrap();
            Step::Stack(if op == "sub" { n } else { -n })
        }
        "leave" => Step::Leave,
        "ret" => Step::Return,
        _ => Step::Other,
    }
}

/// Explore every explicit exit, including collection restarts after callbacks.
/// A collector may skip all work or reach rethrow after releasing every pin.
fn gc_flow(lines: &[String], x86: bool) -> bool {
    let labels = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| Some((l.strip_suffix(':')?, i)))
        .collect::<BTreeMap<_, _>>();
    let mut work = vec![(0usize, 0u8, 0i32)];
    let mut seen = HashSet::new();
    let mut exits = [false; 2];
    while let Some((pc, mut phase, mut depth)) = work.pop() {
        if !seen.insert((pc, phase, depth)) {
            continue;
        }
        let Some(line) = lines.get(pc) else { return false };
        match decode(line) {
            Step::Jump("__rt_gc_rethrow_pending", false) => {
                if phase != 9 || depth != 0 {
                    return false;
                }
                exits[1] = true;
                continue;
            }
            Step::Jump(label, conditional) => {
                let Some(&next) = labels.get(label) else {
                    return false;
                };
                work.push((next, phase, depth));
                if !conditional {
                    continue;
                }
            }
            Step::Stack(change) => {
                depth += change;
                if !(0..=512).contains(&depth) {
                    return false;
                }
            }
            Step::Leave => {
                if !x86 || depth != 72 {
                    return false;
                }
                depth = 0;
            }
            Step::Return => {
                if phase != 0 || depth != 0 {
                    return false;
                }
                exits[0] = true;
                continue;
            }
            Step::Call(symbol) => {
                if depth % 16 != if x86 { 8 } else { 0 } {
                    return false;
                }
                let (required, next) = match symbol {
                    "__rt_gc_collector_begin" => (0, 1),
                    "__rt_gc_prepare_candidates" if matches!(phase, 1 | 3 | 4) => (phase, 2),
                    "__rt_gc_prepare_candidates" => return false,
                    "__rt_gc_mark_reachable" => (2, 2),
                    "__rt_gc_destructors" => (2, 3),
                    "__rt_gc_weak_observers" => (3, 4),
                    "__rt_gc_unpin_reachable" => (4, 5),
                    "__rt_gc_free_begin" => (5, 6),
                    "__rt_gc_finish_candidates" => (6, 7),
                    "__rt_gc_drop_pins" => (7, 8),
                    "__rt_gc_collector_end" => (8, 9),
                    _ if symbol.ends_with("_free_deep") => (6, 6),
                    _ => (phase, phase),
                };
                if phase != required {
                    return false;
                }
                phase = next;
            }
            Step::Other => {}
        }
        work.push((pc + 1, phase, depth));
    }
    exits == [true, true]
}

/// A bypass preserves the static milestone order but leaks pins on one reachable path.
#[test]
fn memoir_gc_cfg() {
    for target in [
        "linux-x86_64",
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
    ] {
        let mut emitter = Emitter::new(Target::parse(target).unwrap());
        super::arrays::emit_gc_collect_cycles(&mut emitter);
        let x86 = target.ends_with("x86_64");
        let lines = emitter
            .output()
            .lines()
            .map(|l| {
                l.split(if x86 { "#" } else { ";" })
                    .next()
                    .unwrap()
                    .split("//")
                    .next()
                    .unwrap()
                    .trim()
                    .replace('\t', " ")
            })
            .collect::<Vec<_>>();
        assert!(gc_flow(&lines, x86), "{target}");
        let at = lines
            .iter()
            .position(|l| l.ends_with(" __rt_gc_drop_pins"))
            .unwrap();
        for bad in [
            if x86 {
                "jz __rt_gc_collect_cycles_done"
            } else {
                "b.eq __rt_gc_collect_cycles_done"
            },
            if x86 { "push rdi" } else { "sub sp, sp, #16" },
        ] {
            let mut mutated = lines.clone();
            mutated.insert(at, bad.into());
            assert!(!gc_flow(&mutated, x86), "{target} {bad}");
        }
    }
}

/// Retain the position of every call, branch, return and stack operation.
/// Include indirect exits and all labels, even if a jump bypasses the cleanup.
fn control_trace(body: &[&str]) -> String {
    let mut trace = String::new();
    for (pc, line) in body.iter().enumerate() {
        let op = line.split_whitespace().next().unwrap_or("");
        if line.ends_with(':')
            || op.starts_with('j')
            || op.starts_with("b.")
            || matches!(
                op,
                "bl" | "blr"
                    | "br"
                    | "b"
                    | "cbz"
                    | "cbnz"
                    | "tbz"
                    | "tbnz"
                    | "call"
                    | "push"
                    | "pop"
                    | "ret"
                    | "leave"
                    | "syscall"
                    | "svc"
                    | "ud2"
                    | "brk"
            )
            || line
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|s| matches!(s, "rsp" | "sp" | "rbp" | "x29" | "x30"))
        {
            trace.push_str(&format!("{pc} {line}\n"));
        }
    }
    trace
}

/// Verify all registered memory helpers, including feature-dependent entry points.
/// Mutate one real control transfer per helper, preserving the instruction count.
#[test]
fn memoir_all_primitive_control_paths() {
    use crate::codegen_support::RuntimeFeatures;
    use sha2::{Digest, Sha256};
    let mut rows = Vec::new();
    for name in [
        "linux-x86_64",
        "linux-aarch64",
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
    ] {
        let target = Target::parse(name).unwrap();
        for (profile, features) in [("base", RuntimeFeatures::none()), ("all", RuntimeFeatures::all())] {
            let mut emitter = Emitter::new(target);
            super::emit_runtime(&mut emitter, features);
            let mut entries = std::mem::take(&mut emitter.memoir_entries);
            let assembly = emitter.output();
            let mut bodies = BTreeMap::<&str, Vec<&str>>::new();
            let mut active = None;
            for line in assembly.lines() {
                let text = line.split(target.line_comment_prefix()).next().unwrap().trim();
                if let Some(label) = text.strip_prefix(".globl ") {
                    let label = label.trim();
                    active = entries.remove(label).then_some(label);
                } else if let Some(label) = active {
                    if !text.is_empty() && !text.starts_with('.') {
                        bodies.entry(label).or_default().push(text);
                    }
                }
            }
            assert!(entries.is_empty(), "{name}: missing {entries:?}");
            let mut digest = Sha256::new();
            let mut mutants = 0;
            for (label, mut body) in bodies.iter().map(|(k, v)| (*k, v.clone())) {
                let trace = control_trace(&body);
                digest.update(label);
                digest.update(trace.as_bytes());
                if let Some(op) = body.iter_mut().find(|line| {
                    let op = line.split_whitespace().next().unwrap_or("");
                    matches!(op, "call" | "bl" | "b" | "jmp" | "ret" | "br" | "blr")
                }) {
                    *op = "nop";
                    assert_ne!(control_trace(&body), trace, "{name} {label}");
                    mutants += 1;
                }
            }
            assert!(mutants > 100, "{name}: only {mutants} mutation sites");
            rows.push(format!(
                "{name} {profile} {} {mutants} {:x}",
                bodies.len(),
                digest.finalize()
            ));
        }
    }
    assert_eq!(
        rows.join("\n"),
        include_str!("memoir_control_baseline.txt").trim()
    );
}

/// Execute the status and pointer branches of the string return adapter.
/// Reject unfamiliar instructions so a changed ABI cannot silently pass.
fn string_persist_count(code: &[&str], present: bool) -> Option<usize> {
    let mut owned = None;
    let mut zero = None;
    let mut calls = 0;
    let mut pc = 0;
    while let Some(&line) = code.get(pc) {
        pc += 1;
        let branch = match line {
            "mov x15, #1" | "mov r11d, 1" => { owned = Some(true); None }
            "mov x15, xzr" | "xor r11d, r11d" => { owned = Some(false); None }
            "test rax, rax" => { zero = Some(!present); None }
            "test r11, r11" => { zero = Some(!owned?); None }
            "cbnz x1, 1f" => present.then_some("1:"),
            "b 973f" => Some("973:"),
            "je 973f" => zero?.then_some("973:"),
            "jne 973f" => (!zero?).then_some("973:"),
            "cbnz x15, 973f" => owned?.then_some("973:"),
            "1:" | "973:" => None,
            "call __rt_str_persist" | "bl __rt_str_persist" => { calls += 1; None }
            _ => return None,
        };
        if let Some(label) = branch {
            pc += code[pc..].iter().position(|&s| s == label)? + 1;
        }
    }
    Some(calls)
}

/// Only a present borrowed string needs a copy, regardless of the native ABI.
#[test]
fn memoir_string_return_semantics() {
    use elephc_memoir::return_ownership::{emit_own_borrowed_string_return, emit_php_return_status};
    for name in ["linux-x86_64", "linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
        let target = Target::parse(name).unwrap();
        for owned in [false, true] {
            let mut emitter = Emitter::new(target);
            emit_php_return_status(&mut emitter, owned);
            emit_own_borrowed_string_return(&mut emitter);
            let asm = emitter.output();
            let mut lines: Vec<_> = asm.lines()
                .map(|s| s.split(target.line_comment_prefix()).next().unwrap().trim())
                .filter(|s| !s.is_empty()).collect();
            for present in [false, true] {
                assert_eq!(string_persist_count(&lines, present), Some(usize::from(present && !owned)), "{name}: {asm}");
            }
            // Invert the status without changing any control transfers.
            lines[0] = match (name, owned) {
                ("linux-x86_64", true) => "xor r11d, r11d",
                ("linux-x86_64", false) => "mov r11d, 1",
                (_, true) => "mov x15, xzr",
                (_, false) => "mov x15, #1",
            };
            assert_eq!(string_persist_count(&lines, true), Some(usize::from(owned)));
        }
    }
}

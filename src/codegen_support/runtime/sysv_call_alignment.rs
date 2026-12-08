//! Purpose:
//! A whole-runtime audit of ONE x86_64 ABI rule: System V requires `rsp % 16 == 0` at every
//! `call`, so the callee is entered with `rsp % 16 == 8`. This module walks every emitted
//! `linux-x86_64` runtime helper, tracks the stack pointer through its control-flow graph,
//! and fails when a `call` sits on the wrong boundary.
//!
//! Called from:
//! - `cargo test --bin elephc` only. The file is `#[cfg(test)]`-gated at its `mod`
//!   declaration in `super`, so it is never compiled into a shipped binary.
//!
//! Key details:
//! - WHY THIS EXISTS. `__rt_array_free_deep` reserved a 24-byte frame after `push rbp` had
//!   already landed rsp on a 16-byte boundary, so every `call` in its body ran 8 bytes off.
//!   That was invisible for as long as the callees were hand-written assembly touching only
//!   integer registers — and then curl arrived. A `CurlHandle` released as an ARRAY ELEMENT
//!   walks `__rt_array_free_deep` -> `__rt_decref_any` -> `__rt_mixed_free_deep` ->
//!   `__rt_curl_easy_free` -> `call r9`, the `elephc_curl` bridge, and libcurl faults on its
//!   first aligned SSE spill onto that stack. It cost a red linux-x86_64 CI shard
//!   (`codegen::curl::multi::multi_get_handles_reports_add_order_and_tracks_removal`,
//!   SIGSEGV after printing every expected line) and a full day to find, because the fault
//!   is libcurl-build-dependent: a distro libcurl tolerates the same misaligned stack.
//! - THE RULE IS ABOUT THE CLASS, NOT THAT ONE HELPER. Any new runtime helper that reserves
//!   an odd multiple of 8 after a single `push` re-arms the same landmine for whatever
//!   bridge is called next. That is what this audit prevents.
//! - THE ALLOWLIST SHRINKS ONLY. Every helper that violates the rule today is named below
//!   WITH the reason it is still there. An allowlisted helper that becomes compliant must be
//!   deleted from the list — [`the_misaligned_call_allowlist_shrinks_only`] fails otherwise,
//!   the same discipline the builtin-parity allowlist uses. The list may never grow without
//!   a deliberate edit that has to justify itself in review.
//! - AARCH64 IS NOT AUDITED HERE and does not need to be: its emitters allocate frames with
//!   `sub sp, sp, #N`, and AArch64 faults on a misaligned SP at the point of use rather than
//!   silently corrupting a callee, so the same class of bug cannot lie dormant there. Both
//!   aarch64 targets passed the curl fixture this audit was written for.

use std::collections::HashMap;

use crate::codegen_support::platform::Target;
use crate::codegen_support::runtime_features::RuntimeFeatures;

/// Helpers whose `call` sites are misaligned TODAY, each with the reason it has not been
/// fixed. Ordered by the shape of the problem, not alphabetically, so a reader can see the
/// two distinct causes.
///
/// NOTHING HERE REACHES THE `elephc_curl` BRIDGE — that was checked, not assumed: none of
/// these helpers calls a decref/release helper, so none of them can reach
/// `__rt_mixed_free_deep`'s resource ladder, and none of them reaches code outside the
/// hand-written runtime any more. (`__rt_usort` was the last that did: its `call r12` entered
/// the user's comparator 8 bytes off, which crashed once a comparator's parameter binding
/// raised the precision deprecation and its error handler reached libc. `__rt_fiber_entry`
/// is entered on an aligned stack; see [`ENTERED_ON_ALIGNED_STACK`].)
const ALLOWED_MISALIGNED_CALLS: &[(&str, &str)] = &[
    // -- No frame at all: the helper calls without adjusting rsp, so the callee is entered
    //    8 bytes off. Every callee here is hand-written assembly that touches only integer
    //    registers, so nothing observes it. The fix is a `sub rsp, 8` / `add rsp, 8` pair
    //    around each call, which is why these are cheap but not free: several are hot leaves.
    ("__rt_hash_key_hash", "frameless: calls __rt_hash_fnv1a, integer-only assembly"),
    ("__rt_hash_key_eq", "frameless: calls __rt_str_eq, integer-only assembly"),
    ("__rt_mixed_is_empty", "frameless: calls __rt_mixed_unbox, integer-only assembly"),
    ("__rt_ftoa_repr", "frameless: calls __rt_float_window, an integer-only leaf"),
    ("__rt_strbuf_finish_owned", "frameless: calls __rt_strbuf_finish, an integer-only leaf"),
    // The two uncaught-exception helpers deliberately have NO entry here: they live in
    // NOT_STATICALLY_ANALYZABLE because their `and rsp, -16` instructions realign every
    // call and defeat the walker. A second entry in this list would silently absorb a real
    // violation if either realignment were removed because analyze() drops `misaligned`
    // findings for unanalyzable helpers, so this list must never double-cover one.
    (
        "__rt_incref",
        "frameless: calls __rt_heap_debug_check_live, and only in --heap-debug builds. \
         The hottest leaf in the runtime; a two-instruction pad here is measurable",
    ),
    (
        "__rt_spl_dll_top",
        "frameless: calls __rt_incref, integer-only assembly",
    ),
    (
        "__rt_spl_dll_bottom",
        "frameless: calls __rt_incref, integer-only assembly",
    ),
    (
        "__rt_spl_dll_current",
        "frameless: calls __rt_incref, integer-only assembly",
    ),
    (
        "__rt_heap_alloc",
        "calls __rt_heap_debug_validate_free_list (--heap-debug builds only), integer-only",
    ),
    // -- PRIVATE SUBROUTINES sharing the exported helper's `rbp` frame: they take no frame of
    //    their own (they read the caller's `[rbp - N]` spills directly), so the `call` between
    //    two of them is always 8 bytes off. Only reachable through their own section's
    //    exported entry, and every callee is integer-only digit/cursor assembly.
    (
        "__rt_date",
        "private frameless subroutines (__rt_date_write_num -> __rt_date_write_2digit and \
         friends) call each other while sharing __rt_date's rbp frame; all integer-only",
    ),
    (
        "__rt_strtotime",
        "private frameless subroutines (-> __rt_strtotime_lc_cursor_linux_x86_64) call each \
         other while sharing __rt_strtotime's rbp frame; all integer-only",
    ),
    // -- A real frame that lands on the wrong parity because the pushes and the `sub` do not
    //    add up to a 16-byte multiple. Mechanically fixable the same way the seven already
    //    corrected helpers were, but each needs its spill-slot offsets re-read first.
    (
        "__rt_wordwrap",
        "multi-push frame off by 8: calls __rt_concat_reserve / __rt_wordwrap_cpy_x86_64, \
         integer-only assembly",
    ),
];

/// Helpers that are never `call`ed: they are entered by a `ret` that pops a synthetic resume
/// address, so their entry `rsp` is 16-byte ALIGNED instead of the usual `8 mod 16`. The
/// walk starts these at residue 0. Each entry names the hand-off that establishes it, and
/// [`synthetic_ret_entries_land_on_an_aligned_stack`] re-derives the residue from the
/// emitted assembly so the claim cannot drift from the code.
const ENTERED_ON_ALIGNED_STACK: &[(&str, &str)] = &[(
    "__rt_fiber_entry",
    "__rt_fiber_construct saves `stack_top - 56` as the fresh fiber's saved_sp with the \
     trampoline address in its top qword; __rt_fiber_switch pops six registers and `ret`s \
     into it, leaving rsp == stack_top, which __rt_fiber_alloc_stack aligned down to 16",
)];

/// Helpers this audit cannot model, each with the construct that defeats it. These are NOT
/// assertions of correctness — they are honest holes, and naming them is what keeps the
/// audit from quietly reporting a clean sweep it never performed.
const NOT_STATICALLY_ANALYZABLE: &[(&str, &str)] = &[
    ("__rt_sprintf", "dynamic frame: `lea rsp, [rsp + rcx + 16]`"),
    (
        "__rt_vsprintf",
        "two paths reach one instruction with different frames (-72 / -88)",
    ),
    (
        "__rt_fiber_switch",
        "loads `rsp` from the target Fiber or main-thread context before restoring saved \
         registers. The signal-guard call before the hand-off is covered by \
         fiber_signal_guard_call_is_sysv_aligned",
    ),
];

/// Entry points reached by `jmp`, not by `call`, with the rsp offset that models their real
/// entry alignment.
///
/// The walk seeds every entry at offset 0, which encodes `rsp % 16 == 8` — the shape a `call`
/// leaves. A shared continuation is different: the helper that jumps to it has already built
/// its own 16-byte-aligned frame, so it arrives at `rsp % 16 == 0`, one boundary away, and
/// every call site inside it reads as misaligned when it is not.
///
/// A GLOBAL LABEL IS WHAT MAKES THIS VISIBLE. `label_global` opens its own
/// `.section .text.<name>`, so the continuation is analysed as a helper in its own right
/// instead of being reached by the walk that jumps into it. The label is global on purpose:
/// macOS dead-strips at atom boundaries, and a branch into another symbol's atom dies with
/// it, so a shared tail has to be a symbol rather than a local label.
///
/// EACH ENTRY RECORDS THE FRAME THAT WAS CHECKED, not an assumption. Every helper that jumps
/// here must arrive at the SAME alignment; a second caller with a different frame makes the
/// entry wrong, and the `walk` conflict check is what catches that.
const JMP_ENTERED_CONTINUATIONS: &[(&str, i64, &str)] = &[(
    "__rt_csv_parse_buffer",
    8,
    "the shared CSV state machine. `__rt_fgetcsv` and `__rt_str_getcsv` both reach it with \
     `push rbp` + `sub rsp, 120` + five callee-saved pushes = 168 bytes, an even multiple of \
     16 counting the return address, so rsp is 0 mod 16 at the `jmp`, not 8.",
)];

/// The release chain a curl handle travels into the C bridge. These may NEVER appear in
/// either allowlist above: allowlisting one of them would re-open exactly the bug this
/// module was written for, and would do it silently.
const CURL_RELEASE_CHAIN: &[&str] = &[
    "__rt_array_free_deep",
    "__rt_hash_free_deep",
    "__rt_object_free_deep",
    "__rt_mixed_free_deep",
    "__rt_decref_any",
    "__rt_decref_array",
    "__rt_decref_mixed",
    "__rt_decref_object",
    "__rt_curl_easy_free",
    "__rt_curl_multi_free",
    "__rt_curl_share_free",
];

/// One emitted helper: its name and its (line number, text) instruction stream.
struct Function {
    name: String,
    body: Vec<(usize, String)>,
}
/// What the walk found in one helper.
struct Analysis {
    /// Set when the helper contains a construct this audit cannot model.
    unanalyzable: Option<String>,
    /// `(line, target, rsp offset from entry)` for every `call` on the wrong boundary.
    misaligned: Vec<(usize, String, i64)>,
}

/// Splits the emitted assembly into helpers, one per `.section .text.<name>` block.
///
/// Directives, comments and blank lines are dropped; labels, assembler-local `.L` ones
/// included, are kept because the walk needs them as branch targets.
fn functions_of(asm: &str) -> Vec<Function> {
    let mut functions: Vec<Function> = Vec::new();
    let mut inside = false;
    for (number, raw) in asm.lines().enumerate() {
        // GC emitters attach inline intent comments to branches as well as calls.
        // They cannot participate in operand or local-label matching.
        let text = raw.split('#').next().unwrap_or_default().trim();
        if let Some(rest) = text.strip_prefix(".section .text.") {
            let name = rest.split(',').next().unwrap_or_default().to_string();
            functions.push(Function { name, body: Vec::new() });
            inside = true;
            continue;
        }
        if text.starts_with(".section") {
            inside = false;
            continue;
        }
        // Assembler-local `.L` labels are branch and call targets, not directives.
        let local_label = text.starts_with(".L") && label_of(text).is_some();
        if !inside || text.is_empty() || text.starts_with('#') || (text.starts_with('.') && !local_label) {
            continue;
        }
        if let Some(function) = functions.last_mut() {
            function.body.push((number + 1, text.to_string()));
        }
    }
    functions
}

/// Returns the label a line declares, if it declares one.
fn label_of(text: &str) -> Option<&str> {
    let name = text.strip_suffix(':')?;
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(name)
}

/// The conditional and unconditional branch mnemonics the emitters use.
fn is_branch(mnemonic: &str) -> bool {
    matches!(
        mnemonic,
        "jmp" | "je" | "jne" | "jz" | "jnz" | "jl" | "jle" | "jg" | "jge" | "jb" | "jbe"
            | "ja" | "jae" | "js" | "jns" | "jo" | "jno" | "jc" | "jnc" | "jp" | "jnp"
            | "jpe" | "jpo" | "jrcxz" | "jecxz"
    )
}

/// True when an instruction writes `rsp` in a way the walk models explicitly elsewhere or
/// cannot model at all.
fn writes_rsp(mnemonic: &str, operands: &str) -> bool {
    matches!(
        mnemonic,
        "mov" | "lea" | "and" | "or" | "xor" | "add" | "sub" | "xchg" | "adc" | "sbb"
    ) && operands.starts_with("rsp,")
}

/// Resolves a GAS local branch target (`1f` / `1b`) to an index in `body`.
fn resolve_local(body: &[(usize, String)], from: usize, target: &str) -> Option<usize> {
    let (digits, direction) = target.split_at(target.len() - 1);
    let wanted = format!("{digits}:");
    match direction {
        "f" => (from + 1..body.len()).find(|&i| body[i].1 == wanted),
        "b" => (0..from).rev().find(|&i| body[i].1 == wanted),
        _ => None,
    }
}


/// Walks ONE control-flow path set, starting at `start`, tracking `rsp`'s offset from that
/// entry point. Returns the construct that defeated it, if any.
///
/// `entry_residue` is `rsp % 16` at `start`: 8 for an ordinary helper (the caller's `call`
/// pushed a return address onto an aligned stack), 0 for one in [`ENTERED_ON_ALIGNED_STACK`].
/// A `call` is correct exactly when `entry_residue + offset` is `0 mod 16`. A path ends at
/// `ret`, at a branch that leaves the helper (a tail call), or at an unmodellable construct.
/// Reaching one instruction with two different offsets means the walk lost track, and the
/// helper is reported as unanalyzable rather than silently half-checked.
/// A register adjustment immediately preceded by `shl <reg>, 4` preserves the offset's
/// residue modulo 16. Its unknown whole blocks do not affect later call alignment.
fn walk(
    body: &[(usize, String)],
    labels: &HashMap<&str, usize>,
    start: usize,
    entry_residue: i64,
    seen: &mut HashMap<usize, i64>,
    misaligned: &mut Vec<(usize, String, i64)>,
) -> Option<String> {
    let mut work = vec![(start, 0i64)];
    while let Some((index, offset)) = work.pop() {
        let Some((line, text)) = body.get(index) else {
            continue;
        };
        match seen.get(&index) {
            Some(&previous) if previous == offset => continue,
            Some(&previous) => {
                return Some(format!(
                    "line {line}: reached with rsp offsets {previous} and {offset}"
                ));
            }
            None => {
                seen.insert(index, offset);
            }
        }

        if label_of(text).is_some() {
            work.push((index + 1, offset));
            continue;
        }

        let (mnemonic, operands) = match text.split_once(' ') {
            Some((head, rest)) => (head, rest.trim()),
            None => (text.as_str(), ""),
        };

        match mnemonic {
            "push" | "pushfq" => work.push((index + 1, offset - 8)),
            "pop" | "popfq" => work.push((index + 1, offset + 8)),
            "leave" => work.push((index + 1, 0)),
            "ret" | "hlt" | "ud2" | "iret" => {}
            "call" => {
                if (entry_residue + offset).rem_euclid(16) != 0 {
                    misaligned.push((*line, operands.to_string(), offset));
                }
                work.push((index + 1, offset));
            }
            _ if writes_rsp(mnemonic, operands) => {
                let rest = operands.trim_start_matches("rsp,").trim();
                let literal = rest.parse::<i64>().ok();
                match (mnemonic, literal) {
                    ("sub", Some(n)) => work.push((index + 1, offset - n)),
                    ("add", Some(n)) => work.push((index + 1, offset + n)),
                    ("sub" | "add", None)
                        if is_register(rest)
                            && index.checked_sub(1).and_then(|previous| body.get(previous))
                                .is_some_and(|(_, previous)| previous == &format!("shl {rest}, 4")) =>
                    {
                        work.push((index + 1, offset));
                    }
                    ("and", Some(-16)) => {
                        // Entry rsp has a known residue, so alignment has an exact relative delta.
                        work.push((index + 1, offset - (entry_residue + offset).rem_euclid(16)));
                    }
                    ("mov", _) if rest == "rbp" => work.push((index + 1, -8)),
                    ("lea", _)
                        if rest.starts_with("[rbp - ") && rest.ends_with(']') =>
                    {
                        let inner = rest
                            .trim_start_matches("[rbp - ")
                            .trim_end_matches(']')
                            .trim()
                            .parse::<i64>()
                            .ok();
                        match inner {
                            Some(n) => work.push((index + 1, -8 - n)),
                            None => {
                                return Some(format!(
                                    "line {line}: unmodelled rsp write `{text}`"
                                ))
                            }
                        }
                    }
                    _ => return Some(format!("line {line}: unmodelled rsp write `{text}`")),
                }
            }
            _ if is_branch(mnemonic) => {
                let target = operands;
                let resolved = if let Some(&target_index) = labels.get(target) {
                    Some(target_index)
                } else if target
                    .strip_suffix(['f', 'b'])
                    .is_some_and(|digits| {
                        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    })
                {
                    match resolve_local(body, index, target) {
                        Some(target_index) => Some(target_index),
                        None => {
                            return Some(format!(
                                "line {line}: unresolved local branch `{text}`"
                            ))
                        }
                    }
                } else if is_register(target) {
                    // A BRIDGE-SLOT TRAMPOLINE is a tail call, not a jump table: the runtime's
                    // only indirect branches are `mov <reg>, QWORD PTR [rip + _..._fn]`
                    // immediately followed by `jmp <reg>` (bcmath's two entry points). The
                    // preceding-load check is what keeps this from silently swallowing a real
                    // computed jump, which would hide every call site behind it.
                    let loads_slot = index
                        .checked_sub(1)
                        .and_then(|previous| body.get(previous))
                        .is_some_and(|(_, previous)| {
                            previous.starts_with(&format!("mov {target}, QWORD PTR [rip + "))
                        });
                    if !loads_slot {
                        return Some(format!("line {line}: indirect branch `{text}`"));
                    }
                    None
                } else {
                    // A branch to a label outside this helper is a TAIL CALL: the callee runs
                    // on this stack with the original return address still at [rsp], so the
                    // path simply ends here.
                    None
                };
                if let Some(target_index) = resolved {
                    work.push((target_index, offset));
                }
                if mnemonic != "jmp" {
                    work.push((index + 1, offset));
                }
            }
            _ => work.push((index + 1, offset)),
        }
    }
    None
}

/// True for a bare register operand (`rcx`, `r10`, `eax`).
fn is_register(operand: &str) -> bool {
    !operand.is_empty()
        && operand.len() <= 4
        && operand.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && operand.starts_with(['r', 'e'])
}

/// Audits every helper emitted in one `.section .text.<name>` block.
///
/// MULTI-ENTRY ON PURPOSE, AND EACH ENTRY WALKS IN ISOLATION. A section is not one function:
/// the emitters lay private subroutines out behind the exported helper — `__rt_date` alone
/// trails nine of them (`__rt_date_write_2digit_linux_x86_64` and friends), each entered by
/// `call` and each sharing the caller's `rbp` frame; `__rt_bcmath_binary` sits behind
/// `__rt_bcmath_call_last_error` the same way. Walking only the section's own name would
/// leave every call site inside those bodies unaudited, which is how they escaped notice
/// until this audit was written.
///
/// The offsets are tracked per walk rather than per section because two entry points into
/// one section legitimately see different frames; sharing one map would report that ordinary
/// arrangement as "the walk lost track". A conflict WITHIN a single walk still means exactly
/// that, and is reported.
fn analyze(function: &Function) -> Analysis {
    let mut labels: HashMap<&str, usize> = HashMap::new();
    for (index, (_, text)) in function.body.iter().enumerate() {
        if let Some(name) = label_of(text) {
            labels.insert(name, index);
        }
    }

    // A helper with no `call` anywhere has nothing for a CALL-SITE audit to check. That is
    // what makes the bcmath bridge trampolines (`mov rcx, [slot]` + `jmp rcx`) a non-event.
    let has_call = function
        .body
        .iter()
        .any(|(_, text)| text == "call" || text.starts_with("call "));
    if !has_call {
        return Analysis { unanalyzable: None, misaligned: Vec::new() };
    }

    let mut visited: HashMap<usize, i64> = HashMap::new();
    let mut misaligned: Vec<(usize, String, i64)> = Vec::new();
    let mut entry = labels.get(function.name.as_str()).copied();
    // Only the exported entry can be a synthetic `ret` target or a jmp-entered continuation;
    // secondary entries are `call`ed, so later walks resume at the ordinary call residue.
    let aligned_entry = ENTERED_ON_ALIGNED_STACK
        .iter()
        .any(|(name, _)| *name == function.name)
        || JMP_ENTERED_CONTINUATIONS
            .iter()
            .any(|(name, _, _)| *name == function.name);
    let mut entry_residue = if aligned_entry { 0 } else { 8 };

    loop {
        let Some(start) = entry else { break };
        let mut seen: HashMap<usize, i64> = HashMap::new();
        if let Some(reason) =
            walk(&function.body, &labels, start, entry_residue, &mut seen, &mut misaligned)
        {
            return Analysis { unanalyzable: Some(reason), misaligned: Vec::new() };
        }
        visited.extend(seen);
        entry_residue = 8;
        entry = function
            .body
            .iter()
            .enumerate()
            .find(|(index, (_, text))| label_of(text).is_some() && !visited.contains_key(index))
            .map(|(index, _)| index);
    }

    // One call site can be reached by two entry walks; report it once.
    misaligned.sort_by_key(|(line, _, _)| *line);
    misaligned.dedup_by_key(|(line, _, _)| *line);
    Analysis { unanalyzable: None, misaligned }
}

/// Audits aligned calls and still rejects a later misaligned call after explicit alignment.
#[test]
fn explicit_stack_alignment_preserves_subsequent_call_checks() {
    for padding in [0, 8, 16, 24] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:".to_string(), format!("sub rsp, {padding}"),
                "and rsp, -16".into(), "call aligned".into(),
                "sub rsp, 8".into(), "call misaligned".into(), "ret".into(),
            ].into_iter().enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert!(analysis.unanalyzable.is_none(), "{padding}: {:?}", analysis.unanalyzable);
        assert_eq!(analysis.misaligned.len(), 1, "{padding}: {:?}", analysis.misaligned);
        assert_eq!(analysis.misaligned[0].1, "misaligned");
    }
}

/// Inline intent comments preserve local flow while an actual misaligned call still fails.
#[test]
fn inline_comments_preserve_call_alignment_control_flow() {
    let assembly = ".section .text.fixture\nfixture:\npush rbp # save frame\nmov rbp, rsp\njmp body # same frame\nbody:\ncall aligned # correctly aligned\nsub rsp, 8 # intentional fault\ncall misaligned # must still be rejected\nleave\nret\n";
    let functions = functions_of(assembly);
    assert_eq!(functions.len(), 1);
    let analysis = analyze(&functions[0]);
    assert!(analysis.unanalyzable.is_none(), "{:?}", analysis.unanalyzable);
    assert_eq!(analysis.misaligned.len(), 1, "{:?}", analysis.misaligned);
    assert_eq!(analysis.misaligned[0].1, "misaligned");
}

/// A frame restored by leave rejoins a frameless return without hiding a missing restore.
#[test]
fn leave_restores_entry_stack_offset_before_shared_return() {
    for restore in ["leave", "nop"] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:", "test rdi, rdi", "jz done", "push rbp", "mov rbp, rsp",
                "sub rsp, 32", "call aligned", restore, "done:", "ret",
            ].into_iter().map(str::to_string).enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert_eq!(analysis.unanalyzable.is_none(), restore == "leave");
        assert!(analysis.misaligned.is_empty());
    }
}

/// Aligned dynamic snapshots remain audited, including a later eight-byte alignment error.
#[test]
fn aligned_dynamic_stack_adjustments_preserve_subsequent_call_checks() {
    for adjustment in ["sub", "add"] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:".to_string(), "push rbp".into(), "mov rbp, rsp".into(),
                "shl r9, 4".into(), format!("{adjustment} rsp, r9"),
                "call aligned".into(), "sub rsp, 8".into(), "call misaligned".into(),
                "mov rsp, rbp".into(), "pop rbp".into(), "ret".into(),
            ].into_iter().enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert!(analysis.unanalyzable.is_none(), "{adjustment}: {:?}", analysis.unanalyzable);
        assert_eq!(analysis.misaligned.len(), 1, "{adjustment}: {:?}", analysis.misaligned);
        assert_eq!(analysis.misaligned[0].1, "misaligned");
    }
}

/// A different stride, overwritten size, or alternate entry must still fail closed.
#[test]
fn unproven_dynamic_stack_adjustments_remain_unanalyzable() {
    for sizing in [
        vec!["shl r9, 3"],
        vec!["shl r8, 4"],
        vec!["shl r9, 4", "inc r9"],
        vec!["shl r9, 4", "alternate:"],
    ] {
        let mut body = vec!["fixture:", "push rbp"];
        body.extend(sizing);
        body.extend(["sub rsp, r9", "call unknown", "ret"]);
        let function = Function {
            name: "fixture".into(),
            body: body.into_iter().map(str::to_string).enumerate().collect(),
        };
        assert!(analyze(&function).unanalyzable.is_some());
    }
}

/// The entry residue decides which frames are correct: the same prologue is aligned when
/// entered by a synthetic `ret` and misaligned when entered by `call`, and vice versa.
#[test]
fn entry_residue_selects_the_correct_call_boundary() {
    for (prologue, aligned_residue) in [
        (&["push rbp", "mov rbp, rsp", "sub rsp, 8"][..], 0),
        (&["push rbp", "mov rbp, rsp"][..], 8),
    ] {
        let mut body = vec!["fixture:"];
        body.extend(prologue);
        body.extend(["call callee", "ud2"]);
        let body: Vec<(usize, String)> =
            body.into_iter().map(str::to_string).enumerate().collect();
        let labels: HashMap<&str, usize> = HashMap::from([("fixture", 0)]);
        for residue in [0, 8] {
            let mut misaligned = Vec::new();
            let reason = walk(&body, &labels, 0, residue, &mut HashMap::new(), &mut misaligned);
            assert!(reason.is_none(), "{prologue:?}/{residue}: {reason:?}");
            assert_eq!(misaligned.is_empty(), residue == aligned_residue, "{prologue:?}/{residue}");
        }
    }
}

/// ENTERED_ON_ALIGNED_STACK IS DERIVED, NOT ASSUMED. Re-reads the emitted fiber hand-off and
/// checks that the first `ret` into `__rt_fiber_entry` leaves rsp exactly at the 16-aligned
/// stack top, and that nothing in the runtime `call`s the trampoline instead.
#[test]
fn synthetic_ret_entries_land_on_an_aligned_stack() {
    let asm = runtime_asm(RuntimeFeatures::all());
    let functions = functions_of(&asm);
    let body_of = |name: &str| -> Vec<String> {
        functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("the all-features runtime must emit {name}"))
            .body
            .iter()
            .map(|(_, text)| text.clone())
            .collect()
    };

    for (name, _) in ENTERED_ON_ALIGNED_STACK {
        assert_eq!(*name, "__rt_fiber_entry", "derive the entry residue for {name} here");
        assert!(
            !ALLOWED_MISALIGNED_CALLS.iter().any(|(listed, _)| listed == name),
            "{name} is audited with its real entry residue; it must not also be allowlisted"
        );
        assert!(
            !asm.lines().any(|line| {
                let text = line.split('#').next().unwrap_or_default().trim();
                text == format!("call {name}") || text == format!("jmp {name}")
            }),
            "{name} is entered by a synthetic `ret`; a direct call or jump breaks residue 0"
        );
    }

    // stack_top is aligned down to 16 by the allocator.
    assert!(body_of("__rt_fiber_alloc_stack").iter().any(|text| text == "and rdx, -16"));

    // The constructor carves `frame` bytes below stack_top and stores the trampoline at `slot`.
    let construct = body_of("__rt_fiber_construct");
    let frame: i64 = construct
        .iter()
        .find_map(|text| text.strip_prefix("lea r10, [rdx - ")?.strip_suffix(']')?.parse().ok())
        .expect("__rt_fiber_construct must carve the initial frame below stack_top");
    let store = construct
        .iter()
        .position(|text| text.starts_with("mov QWORD PTR [r10 + ") && text.ends_with("], r11"))
        .expect("__rt_fiber_construct must store the trampoline into the initial frame");
    assert!(construct[store - 1].contains("__rt_fiber_entry"), "{}", construct[store - 1]);
    let slot: i64 = construct[store]
        .trim_start_matches("mov QWORD PTR [r10 + ")
        .trim_end_matches("], r11")
        .parse()
        .expect("the trampoline slot offset is a literal");

    // The switch's restore path pops `pops` registers from saved_sp, then `ret`s.
    let switch = body_of("__rt_fiber_switch");
    let restore = switch
        .iter()
        .position(|text| text == "__rt_fiber_switch_restore:")
        .expect("__rt_fiber_switch must have a restore path");
    let ret = restore
        + switch[restore..]
            .iter()
            .position(|text| text == "ret")
            .expect("the restore path ends in ret");
    assert!(switch[restore + 1..ret].iter().all(|text| text.starts_with("pop ")));
    let pops = (ret - restore - 1) as i64;

    assert_eq!(slot, 8 * pops, "the ret must pop exactly the trampoline slot");
    let entry_rsp_from_top = -frame + 8 * pops + 8;
    assert_eq!(entry_rsp_from_top, 0, "__rt_fiber_entry must start at the aligned stack top");
}

/// Renders the `linux-x86_64` runtime for one feature set.
fn runtime_asm(features: RuntimeFeatures) -> String {
    crate::codegen_support::generate_runtime_with_features(
        8_388_608,
        Target::parse("linux-x86_64").expect("linux-x86_64 is a supported target"),
        features,
    )
}

/// Audits both feature profiles and returns, per helper name, whether it was seen at all,
/// whether it violated, and whether it was unanalyzable.
fn audit() -> (HashMap<String, Vec<(usize, String, i64)>>, HashMap<String, String>, Vec<String>) {
    let mut violations: HashMap<String, Vec<(usize, String, i64)>> = HashMap::new();
    let mut unanalyzable: HashMap<String, String> = HashMap::new();
    let mut seen: Vec<String> = Vec::new();
    for features in [RuntimeFeatures::none(), RuntimeFeatures::all()] {
        let asm = runtime_asm(features);
        for function in functions_of(&asm) {
            let result = analyze(&function);
            seen.push(function.name.clone());
            if let Some(reason) = result.unanalyzable {
                unanalyzable.entry(function.name).or_insert(reason);
            } else if !result.misaligned.is_empty() {
                violations.entry(function.name).or_insert(result.misaligned);
            }
        }
    }
    (violations, unanalyzable, seen)
}

/// EVERY `call` IN THE x86_64 RUNTIME MUST LEAVE THE CALLEE A 16-BYTE-ALIGNED STACK.
///
/// A failure here means a helper reserved a frame that is not a 16-byte multiple (counting
/// its pushes), and every `call` below it hands the callee a stack System V forbids. That is
/// invisible until something the runtime calls is real C — which is what turned
/// `__rt_array_free_deep`'s 24-byte frame into a SIGSEGV inside libcurl.
#[test]
fn every_x86_64_runtime_call_site_is_sysv_aligned() {
    let (violations, _, _) = audit();
    let allowed: Vec<&str> = ALLOWED_MISALIGNED_CALLS.iter().map(|(name, _)| *name).collect();
    let mut unexpected: Vec<String> = violations
        .iter()
        .filter(|(name, _)| !allowed.contains(&name.as_str()))
        .map(|(name, calls)| {
            let (line, target, offset) = &calls[0];
            let needed = if ENTERED_ON_ALIGNED_STACK.iter().any(|(listed, _)| listed == name) {
                0
            } else {
                8
            };
            format!(
                "{name} calls {target} at line {line} with rsp {offset} bytes past its entry \
                 ({} mod 16, needs {needed})",
                offset.rem_euclid(16)
            )
        })
        .collect();
    unexpected.sort();
    assert!(
        unexpected.is_empty(),
        "these x86_64 runtime helpers call on a stack System V forbids. Round the frame up \
         to a 16-byte multiple (counting pushes) rather than adding the helper to \
         ALLOWED_MISALIGNED_CALLS — a bridge called from here faults:\n  {}",
        unexpected.join("\n  ")
    );
}

/// THE ALLOWLIST SHRINKS ONLY. A helper that has been fixed must leave the list, or the list
/// stops describing reality and the next reader trusts it anyway.
#[test]
fn the_misaligned_call_allowlist_shrinks_only() {
    let (violations, unanalyzable, seen) = audit();
    let mut stale = Vec::new();
    for (name, reason) in ALLOWED_MISALIGNED_CALLS {
        if !seen.iter().any(|emitted| emitted == name) {
            stale.push(format!("{name} is no longer emitted at all ({reason})"));
        } else if !violations.contains_key(*name) && !unanalyzable.contains_key(*name) {
            stale.push(format!("{name} is aligned now — delete it ({reason})"));
        }
    }
    stale.sort();
    assert!(
        stale.is_empty(),
        "ALLOWED_MISALIGNED_CALLS must shrink as helpers are fixed:\n  {}",
        stale.join("\n  ")
    );
}

/// The same discipline for the holes: a helper this audit learns to model must leave the
/// unanalyzable list, so the list keeps naming exactly what is NOT being checked.
#[test]
fn the_unanalyzable_allowlist_shrinks_only() {
    let (_, unanalyzable, seen) = audit();
    let mut stale = Vec::new();
    for (name, reason) in NOT_STATICALLY_ANALYZABLE {
        if !seen.iter().any(|emitted| emitted == name) {
            stale.push(format!("{name} is no longer emitted at all ({reason})"));
        } else if !unanalyzable.contains_key(*name) {
            stale.push(format!("{name} is analyzable now — delete it ({reason})"));
        }
    }
    let mut unlisted: Vec<String> = unanalyzable
        .iter()
        .filter(|(name, _)| {
            !NOT_STATICALLY_ANALYZABLE
                .iter()
                .any(|(listed, _)| listed == &name.as_str())
        })
        .map(|(name, reason)| format!("{name}: {reason}"))
        .collect();
    stale.sort();
    unlisted.sort();
    assert!(
        stale.is_empty(),
        "NOT_STATICALLY_ANALYZABLE must shrink:\n  {}",
        stale.join("\n  ")
    );
    assert!(
        unlisted.is_empty(),
        "these helpers defeated the walk and are not named as holes, so \
         every_x86_64_runtime_call_site_is_sysv_aligned silently skipped them:\n  {}",
        unlisted.join("\n  ")
    );
}

/// THE CURL RELEASE CHAIN IS NEVER ALLOWLISTED. Muting one of these is how the original bug
/// would come back, so the prohibition is a test rather than a comment.
#[test]
fn the_curl_release_chain_is_never_allowlisted() {
    for helper in CURL_RELEASE_CHAIN {
        assert!(
            !ALLOWED_MISALIGNED_CALLS.iter().any(|(name, _)| name == helper),
            "{helper} is on the path a CurlHandle takes into the elephc_curl bridge; it must \
             be FIXED, never allowlisted"
        );
        assert!(
            !NOT_STATICALLY_ANALYZABLE.iter().any(|(name, _)| name == helper),
            "{helper} is on the path a CurlHandle takes into the elephc_curl bridge; the \
             audit must keep being able to check it"
        );
    }
}

/// THE LIBRARY C ENTRIES ARE AUDITED TOO. A host calls an export wrapper with the SysV entry
/// residue, and the callee-saved shim in front of it adds five pushes and a copy of the stack
/// arguments before calling the body. Every call in the shim, the wrappers (scalar, owned
/// string, stack arguments, hidden collector, `--with-apm` trampolines) and the lifecycle
/// entries must still land on a 16-byte boundary.
///
/// The walk starts at the public symbol and at the local `_sysv_body` the shim calls, both entered
/// with the `call` residue. Unlike [`analyze`], it does not seed every unvisited label: a
/// wrapper keeps an invalid-argument block that no branch reaches when the export takes no
/// string, and walking that dead block from offset 0 would report a call nothing can make.
#[test]
fn library_c_entries_are_sysv_aligned() {
    use crate::codegen_support::cdylib::c_entry_tests::fixture_library_asm;
    use crate::codegen_support::cdylib::LibraryApm;
    use crate::codegen_support::emit::Emitter;

    let target = Target::parse("linux-x86_64").expect("linux-x86_64 is a supported target");
    let apm = Some(LibraryApm { collector: true, rules: false });
    let mut shims = 0;
    for (flavour, emitter, apm) in [
        ("cdylib", Emitter::new_cdylib(target), None),
        ("staticlib", Emitter::new_staticlib(target), None),
        ("cdylib --with-apm", Emitter::new_cdylib(target), apm),
    ] {
        let asm = fixture_library_asm(emitter, apm);
        for function in functions_of(&asm) {
            let mut labels: HashMap<&str, usize> = HashMap::new();
            for (index, (_, text)) in function.body.iter().enumerate() {
                if let Some(name) = label_of(text) {
                    labels.insert(name, index);
                }
            }
            let body = format!(".L{}_sysv_body", function.name);
            let mut misaligned = Vec::new();
            for entry in [function.name.as_str(), body.as_str()] {
                let Some(&start) = labels.get(entry) else { continue };
                if entry == body {
                    shims += 1;
                }
                let mut walked = HashMap::new();
                let failure =
                    walk(&function.body, &labels, start, 8, &mut walked, &mut misaligned);
                assert!(failure.is_none(), "{flavour} {entry}: {failure:?}");
            }
            assert!(
                misaligned.is_empty(),
                "{flavour} {} calls on a misaligned stack: {misaligned:?}",
                function.name
            );
        }
    }
    assert!(shims > 30, "only {shims} shimmed library entries were walked");
}

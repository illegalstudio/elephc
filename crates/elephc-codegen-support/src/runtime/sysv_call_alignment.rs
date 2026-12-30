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

use elephc_core::platform::Target;
use crate::runtime_features::RuntimeFeatures;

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
pub const ALLOWED_MISALIGNED_CALLS: &[(&str, &str)] = &[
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
pub const ENTERED_ON_ALIGNED_STACK: &[(&str, &str)] = &[(
    "__rt_fiber_entry",
    "__rt_fiber_construct saves `stack_top - 56` as the fresh fiber's saved_sp with the \
     trampoline address in its top qword; __rt_fiber_switch pops six registers and `ret`s \
     into it, leaving rsp == stack_top, which __rt_fiber_alloc_stack aligned down to 16",
)];

/// Helpers this audit cannot model, each with the construct that defeats it. These are NOT
/// assertions of correctness — they are honest holes, and naming them is what keeps the
/// audit from quietly reporting a clean sweep it never performed.
pub const NOT_STATICALLY_ANALYZABLE: &[(&str, &str)] = &[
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

/// The release chain a curl handle travels into the C bridge. These may NEVER appear in
/// either allowlist above: allowlisting one of them would re-open exactly the bug this
/// module was written for, and would do it silently.
pub const CURL_RELEASE_CHAIN: &[&str] = &[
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
pub struct Function {
    pub name: String,
    pub body: Vec<(usize, String)>,
}

/// What the walk found in one helper.
pub struct Analysis {
    /// Set when the helper contains a construct this audit cannot model.
    pub unanalyzable: Option<String>,
    /// `(line, target, rsp offset from entry)` for every `call` on the wrong boundary.
    pub misaligned: Vec<(usize, String, i64)>,
}

/// Splits the emitted assembly into helpers, one per `.section .text.<name>` block.
///
/// Directives, comments and blank lines are dropped; labels, assembler-local `.L` ones
/// included, are kept because the walk needs them as branch targets.
pub fn functions_of(asm: &str) -> Vec<Function> {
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
pub fn label_of(text: &str) -> Option<&str> {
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
pub fn walk(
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
pub fn analyze(function: &Function) -> Analysis {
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
    // Only the exported entry can be a synthetic `ret` target; secondary entries are `call`ed.
    let mut entry_residue = if ENTERED_ON_ALIGNED_STACK
        .iter()
        .any(|(name, _)| *name == function.name)
    {
        0
    } else {
        8
    };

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








/// Renders the `linux-x86_64` runtime for one feature set.
pub fn runtime_asm(features: RuntimeFeatures) -> String {
    crate::runtime_hooks::generate_runtime_with_features(
        8_388_608,
        Target::parse("linux-x86_64").expect("linux-x86_64 is a supported target"),
        features,
    )
}

/// Audits both feature profiles and returns, per helper name, whether it was seen at all,
/// whether it violated, and whether it was unanalyzable.
pub fn audit() -> (HashMap<String, Vec<(usize, String, i64)>>, HashMap<String, String>, Vec<String>) {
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







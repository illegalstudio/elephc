//! Purpose:
//! Relaxes only AArch64 conditional branches whose generated targets exceed the
//! architecture's short branch encodings.
//!
//! Called from:
//! - `crate::codegen::finalize_user_asm()` after user text and metadata are complete.
//!
//! Key details:
//! - Symbolic source distance is a conservative proxy for instruction distance;
//!   nearby branches remain compact, while far branches use an inverse-condition island.

use crate::fast_hash::FastMap as HashMap;
use std::fmt::Write;

use crate::codegen::platform::{Arch, Platform, Target};
use crate::codegen_support::emit::{relax_may_be_branch, relax_symbol_name, RelaxScan};

const CONDITIONAL_SOURCE_DISTANCE: usize = 768 * 1024;
const TEST_BIT_SOURCE_DISTANCE: usize = 24 * 1024;
const WIDE_BRANCH_SOURCE_DISTANCE: usize = 96 * 1024 * 1024;

/// Parsed symbolic AArch64 conditional branch.
struct ConditionalBranch<'a> {
    inverse_mnemonic: &'static str,
    leading_operands: &'a str,
    target: &'a str,
    source_limit: usize,
}

/// Rewrites only symbolic AArch64 conditional branches whose targets are conservatively far.
#[cfg(test)]
pub(super) fn relax_conditional_branches(assembly: String, target: Target) -> String {
    let edits = conditional_branch_relaxations(&[&assembly], target);
    super::user_assembly::UserAssembly::new(None, assembly, edits, String::new()).into_string()
}

/// Returns the out-of-range conditional branches of the concatenation of `pieces` as
/// replacement edits, with offsets into that concatenation. Each piece ends on a line boundary.
///
/// Test-only entry point: production callers pass the emitter's recorded tables through
/// [`conditional_branch_relaxations_with`] and never scan the finished text.
#[cfg(test)]
pub(super) fn conditional_branch_relaxations(
    pieces: &[&str],
    target: Target,
) -> Vec<super::user_assembly::TextEdit> {
    conditional_branch_relaxations_with(pieces, target, None)
}

/// Returns the out-of-range branches of the concatenation of `pieces` as replacement edits.
///
/// When `scan` carries the emitter's label and branch tables, the text is not scanned: only the
/// recorded branch lines are read. `None` scans every line. Production currently always takes the
/// scanning path (see the `ELEPHC_RELAX_TABLE` opt-in below): the recorded table has been measured
/// incomplete on the Symfony demo, and a missing label silently leaves a far branch unrelaxed.
pub(super) fn conditional_branch_relaxations_with(
    pieces: &[&str],
    target: Target,
    scan: Option<&RelaxScan>,
) -> Vec<super::user_assembly::TextEdit> {
    // The recorded table has been measured incomplete on the Symfony demo: shared-body replays,
    // spilled prefixes and deferred-body rollbacks left 102 457 labels out of it, so branches to
    // them were never relaxed and `as` failed with "fixup value out of range". Scanning the
    // listing is always correct and costs about 5 s of a ~260 s CPU build, so it is the default
    // until the recorder is proven complete on that build. `ELEPHC_RELAX_TABLE=1` opts back into
    // the table once its completeness is fixed and tested.
    let table = if std::env::var_os("ELEPHC_RELAX_TABLE").is_some() {
        scan
    } else {
        None
    };
    conditional_branch_relaxations_table(pieces, target, table)
}

/// Implementation behind [`conditional_branch_relaxations_with`]: `scan` selects the recorded
/// table (only recorded branch lines are read) or the full text scan (`None`).
fn conditional_branch_relaxations_table(
    pieces: &[&str],
    target: Target,
    scan: Option<&RelaxScan>,
) -> Vec<super::user_assembly::TextEdit> {
    if target.arch != Arch::AArch64 {
        return Vec::new();
    }

    // The house hasher, not SipHash: this map takes one insert per label in a 1.4 GB listing
    // and is only ever probed by `get`, never iterated, so nothing depends on its order. A
    // sample of the late codegen window caught `sip::Hasher::write` here.
    let mut labels: HashMap<&str, usize> = HashMap::default();
    let candidates: Vec<usize> = match scan {
        Some(scan) if scan.is_empty() => return Vec::new(),
        Some(scan) => {
            // Sized up front: 2.6 million labels in a 1 GB listing otherwise rehash the table a
            // dozen times as it grows.
            labels.reserve(scan.label_count());
            for (name, source) in scan.labels() {
                labels.insert(name, source as usize);
            }
            scan.branch_offsets().map(|offset| offset as usize).collect()
        }
        None => {
            // Sized up front: 2.6 million labels in a 1 GB listing (about one per 400 bytes)
            // otherwise rehash the table a dozen times as it grows.
            labels.reserve(pieces.iter().map(|piece| piece.len()).sum::<usize>() / 400);
            // The first pass also notes every instruction that may be a branch, so the second
            // pass reads those alone: on the Symfony demo they are 17 of 107 million lines, and
            // splitting and classifying every line a second time was half of this function's cost.
            let mut candidates: Vec<usize> = Vec::new();
            let mut source_offset = 0usize;
            for line in pieces.iter().flat_map(|piece| lines_of(piece)) {
                #[cfg(test)]
                LINES_CLASSIFIED.with(|count| count.set(count.get() + 1));
                match classify(line) {
                    Line::Label(label) => {
                        if relax_symbol_name(label) {
                            labels.insert(label, source_offset);
                        }
                    }
                    Line::Instruction(trimmed) => {
                        if relax_may_be_branch(trimmed) {
                            candidates.push(source_offset);
                        }
                    }
                    Line::Other => {}
                }
                source_offset += line.len();
            }
            candidates
        }
    };

    // Only the relaxed branches differ from the text; each becomes one edit covering its line.
    let mut edits = Vec::new();
    let mut piece_index = 0usize;
    let mut piece_start = 0usize;
    let total: usize = pieces.iter().map(|piece| piece.len()).sum();
    for source_offset in candidates {
        // A recorded offset the final text does not contain means the table and the text
        // disagree (a rewrite the recording did not see). Scanning is always correct, so fall
        // back instead of trusting the offset.
        if source_offset >= total {
            // The table and the text disagree (a rewrite the recording did not see). Scanning
            // is always correct, so fall back; debug builds fail loudly so the recorder is fixed
            // instead of the fallback silently hiding it.
            debug_assert!(
                false,
                "relaxation table offset {source_offset} beyond {total} bytes"
            );
            return conditional_branch_relaxations_with(pieces, target, None);
        }
        // Candidates are in text order, so the piece holding one is at or after the last's.
        while piece_index + 1 < pieces.len()
            && piece_start + pieces[piece_index].len() <= source_offset
        {
            piece_start += pieces[piece_index].len();
            piece_index += 1;
        }
        let piece = pieces[piece_index];
        let local = source_offset - piece_start;
        let end = memchr::memchr(b'\n', &piece.as_bytes()[local..]).map_or(piece.len(), |at| local + at + 1);
        let line = &piece[local..end];
        #[cfg(test)]
        LINES_CLASSIFIED.with(|count| count.set(count.get() + 1));
        let Line::Instruction(trimmed) = classify(line) else {
            continue;
        };
        if let Some(far) = far_unconditional_branch(trimmed, &labels, source_offset) {
            let mut replacement = String::new();
            emit_far_unconditional_branch(&mut replacement, &far, target);
            edits.push(super::user_assembly::TextEdit {
                start: source_offset,
                end: source_offset + line.len(),
                replacement,
            });
            continue;
        }
        let expansion = maybe_conditional_branch(trimmed)
            .then(|| parse_conditional_branch(trimmed))
            .flatten()
            .and_then(|branch| {
                let target_offset = *labels.get(branch.target)?;
                let distance = source_offset.abs_diff(target_offset);
                (distance > branch.source_limit).then_some((branch, distance))
            });

        if let Some((branch, distance)) = expansion {
            let mut replacement = String::new();
            emit_relaxed_branch(&mut replacement, &branch, target, source_offset, distance);
            edits.push(super::user_assembly::TextEdit {
                start: source_offset,
                end: source_offset + line.len(),
                replacement,
            });
        }
    }
    if scan.is_some() && std::env::var_os("ELEPHC_RELAX_COMPARE").is_some() {
        let scanned = conditional_branch_relaxations_with(pieces, target, None);
        let table_starts: crate::fast_hash::FastSet<usize> =
            edits.iter().map(|edit| edit.start).collect();
        let scan_starts: crate::fast_hash::FastSet<usize> =
            scanned.iter().map(|edit| edit.start).collect();
        let missing: Vec<&super::user_assembly::TextEdit> = scanned
            .iter()
            .filter(|edit| !table_starts.contains(&edit.start))
            .collect();
        let extra: Vec<&super::user_assembly::TextEdit> = edits
            .iter()
            .filter(|edit| !scan_starts.contains(&edit.start))
            .collect();
        eprintln!(
            "relax compare: table {} scan {} missing {} extra {}",
            edits.len(),
            scanned.len(),
            missing.len(),
            extra.len()
        );
        for edit in missing.iter().take(8) {
            let at = edit.start;
            let end = pieces
                .iter()
                .scan(0usize, |base, piece| {
                    let start = *base;
                    *base += piece.len();
                    Some((start, piece))
                })
                .find_map(|(base, piece)| {
                    (at >= base && at < base + piece.len()).then(|| {
                        let local = at - base;
                        let line_end = memchr::memchr(b'\n', &piece.as_bytes()[local..])
                            .map_or(piece.len(), |offset| local + offset);
                        &piece[local..line_end]
                    })
                })
                .unwrap_or("");
            let text = end.trim();
            let operands = text.split_once(' ').map(|(_, rest)| rest).unwrap_or("");
            let target = operands
                .rsplit_once(',')
                .map(|(_, rest)| rest)
                .unwrap_or(operands)
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let resolved = labels.get(target).map(|offset| *offset as i64 - at as i64);
            eprintln!("relax missing at {at}: {text} target {target} resolved {resolved:?}");
        }
        return scanned;
    }
    edits
}

#[cfg(test)]
thread_local! {
    /// Lines `conditional_branch_relaxations` split off and classified, both passes together.
    pub(super) static LINES_CLASSIFIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One assembly line, classified without trimming lines that need no trimmed form.
enum Line<'a> {
    /// `name:` -- the label name.
    Label(&'a str),
    /// A line that assembles to code, trimmed.
    Instruction(&'a str),
    /// Blank, comment or directive.
    Other,
}

/// Iterates the lines of `text`, each with its trailing `\n`, splitting on `memchr`.
///
/// `str::split_inclusive('\n')` runs a char searcher; on the 2.7 GB Symfony demo listing it and
/// the per-line `trim` were 3.3 s of the 4.8 s these two passes took.
fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    std::iter::from_fn(move || {
        if start >= bytes.len() {
            return None;
        }
        let end = memchr::memchr(b'\n', &bytes[start..]).map_or(bytes.len(), |at| start + at + 1);
        let line = &text[start..end];
        start = end;
        Some(line)
    })
}

/// Classifies one line the way the two passes need it.
fn classify(line: &str) -> Line<'_> {
    let bytes = line.as_bytes();
    let Some(first) = bytes.iter().position(|byte| !byte.is_ascii_whitespace()) else {
        return Line::Other;
    };
    let last = bytes.iter().rposition(|byte| !byte.is_ascii_whitespace()).unwrap_or(first);
    if bytes[last] == b':' {
        return Line::Label(&line[first..last]);
    }
    match bytes[first] {
        b';' | b'.' | b'#' => Line::Other,
        b'/' if bytes.get(first + 1) == Some(&b'/') => Line::Other,
        _ => Line::Instruction(&line[first..=last]),
    }
}

/// Unconditional `b`/`bl` reach +/-128 MB. A program whose text is larger than that relies on
/// the linker's branch islands, and Apple's `ld` stops placing them ("branch islands: maximum
/// cluster count reached") once the text passes roughly 2 GB: the Symfony demo failed to link
/// with a `bl` to a closure 224 MB away. Branches to a label of the same user text that sits
/// more than this many bytes of SOURCE away are rewritten to an address-materializing jump,
/// which reaches +/-4 GB. Source distance is an over-estimate of code distance (indentation,
/// comments and directives add text but no code), so the threshold only relaxes a few more
/// branches than strictly needed; a relaxed branch is still correct, and code distance can
/// never exceed source distance, so the 28 MB margin to the 128 MB limit stays generous.
const FAR_UNCONDITIONAL_SOURCE_DISTANCE: usize = 100 * 1024 * 1024;

/// An unconditional branch whose target is too far for its 26-bit immediate.
struct FarUnconditionalBranch<'a> {
    /// `bl` keeps the return address (`blr`), `b` does not (`br`).
    links: bool,
    target: &'a str,
}

/// Returns the unconditional branch on `trimmed` when its user-text target is out of reach.
///
/// Targets outside the user text (runtime helpers, libc stubs) are not in `labels` and stay as
/// they are: the linker still islands those, and a libc symbol would need a GOT load instead.
fn far_unconditional_branch<'a>(
    trimmed: &'a str,
    labels: &HashMap<&str, usize>,
    source_offset: usize,
) -> Option<FarUnconditionalBranch<'a>> {
    // Byte tests first: this runs for every instruction of the listing, and only `b ` / `bl `
    // can match, so the char-searching split below is for the few lines that can.
    let bytes = trimmed.as_bytes();
    let starts_branch = bytes.first() == Some(&b'b')
        && match bytes.get(1) {
            Some(b' ' | b'\t') => true,
            Some(b'l') => matches!(bytes.get(2), Some(b' ' | b'\t')),
            _ => false,
        };
    if !starts_branch {
        return None;
    }
    let (mnemonic, operand) = split_mnemonic(trimmed)?;
    let links = match mnemonic {
        "b" => false,
        "bl" => true,
        _ => return None,
    };
    let target = operand.split(';').next()?.trim();
    if !relax_symbol_name(target) {
        return None;
    }
    let target_offset = *labels.get(target)?;
    let distance = source_offset.abs_diff(target_offset);
    (distance > FAR_UNCONDITIONAL_SOURCE_DISTANCE).then_some(FarUnconditionalBranch { links, target })
}

/// Writes the +/-4 GB form of one far unconditional branch through the intra-procedure-call
/// scratch register `x16`, which the AAPCS64 leaves to exactly this kind of veneer.
fn emit_far_unconditional_branch(output: &mut String, branch: &FarUnconditionalBranch<'_>, target: Target) {
    match target.platform {
        Platform::MacOS => {
            let _ = writeln!(output, "    adrp x16, {}@PAGE", branch.target);
            let _ = writeln!(output, "    add x16, x16, {}@PAGEOFF", branch.target);
        }
        Platform::Linux => {
            let _ = writeln!(output, "    adrp x16, {}", branch.target);
            let _ = writeln!(output, "    add x16, x16, :lo12:{}", branch.target);
        }
        Platform::Windows => unreachable!("AArch64 Windows codegen is unsupported"),
    }
    let _ = writeln!(output, "    {} x16", if branch.links { "blr" } else { "br" });
}

/// Returns whether a line could possibly be one of the branches the parser accepts.
///
/// Every mnemonic `parse_conditional_branch` handles -- `b.<cond>`, `cbz`, `cbnz`, `tbz`,
/// `tbnz` -- starts with one of three letters, so anything else cannot parse and does not need
/// the trim, the whitespace split and the mnemonic match the parser would spend on it. That
/// work ran once per line of a 42-million-line listing.
fn maybe_conditional_branch(line: &str) -> bool {
    matches!(
        line.as_bytes().iter().find(|byte| !byte.is_ascii_whitespace()),
        Some(b'b' | b'c' | b't')
    )
}

/// Parses the condition, preserved operands, and symbolic target from one assembly line.
fn parse_conditional_branch(line: &str) -> Option<ConditionalBranch<'_>> {
    let trimmed = line.trim();
    let (mnemonic, operands) = split_mnemonic(trimmed)?;
    let operands = operands.trim();

    let branch = if let Some(condition) = mnemonic.strip_prefix("b.") {
        let inverse_mnemonic = match condition {
            "eq" => "b.ne",
            "ne" => "b.eq",
            "cs" => "b.cc",
            "cc" => "b.cs",
            "hs" => "b.lo",
            "lo" => "b.hs",
            "mi" => "b.pl",
            "pl" => "b.mi",
            "vs" => "b.vc",
            "vc" => "b.vs",
            "hi" => "b.ls",
            "ls" => "b.hi",
            "ge" => "b.lt",
            "lt" => "b.ge",
            "gt" => "b.le",
            "le" => "b.gt",
            _ => return None,
        };
        ConditionalBranch {
            inverse_mnemonic,
            leading_operands: "",
            target: operands,
            source_limit: CONDITIONAL_SOURCE_DISTANCE,
        }
    } else if matches!(mnemonic, "cbz" | "cbnz") {
        let (register, target) = operands.split_once(',')?;
        ConditionalBranch {
            inverse_mnemonic: if mnemonic == "cbz" { "cbnz" } else { "cbz" },
            leading_operands: register.trim(),
            target: target.trim(),
            source_limit: CONDITIONAL_SOURCE_DISTANCE,
        }
    } else if matches!(mnemonic, "tbz" | "tbnz") {
        let (register_and_bit, target) = operands.rsplit_once(',')?;
        ConditionalBranch {
            inverse_mnemonic: if mnemonic == "tbz" { "tbnz" } else { "tbz" },
            leading_operands: register_and_bit.trim(),
            target: target.trim(),
            source_limit: TEST_BIT_SOURCE_DISTANCE,
        }
    } else {
        return None;
    };

    relax_symbol_name(branch.target).then_some(branch)
}

/// Emits an inverse-condition island and selects a register-free or absolute far jump.
fn emit_relaxed_branch(
    output: &mut String,
    branch: &ConditionalBranch<'_>,
    target: Target,
    branch_offset: usize,
    distance: usize,
) {
    let skip_label = match target.platform {
        Platform::MacOS => format!("L_elephc_relaxed_branch_{}", branch_offset),
        Platform::Linux | Platform::Windows => {
            format!(".L_elephc_relaxed_branch_{}", branch_offset)
        }
    };
    if branch.leading_operands.is_empty() {
        let _ = writeln!(output, "    {} {}", branch.inverse_mnemonic, skip_label);
    } else {
        let _ = writeln!(
            output,
            "    {} {}, {}",
            branch.inverse_mnemonic, branch.leading_operands, skip_label
        );
    }

    if distance <= WIDE_BRANCH_SOURCE_DISTANCE {
        let _ = writeln!(output, "    b {}", branch.target);
    } else {
        match target.platform {
            Platform::MacOS => {
                let _ = writeln!(output, "    adrp x16, {}@PAGE", branch.target);
                let _ = writeln!(output, "    add x16, x16, {}@PAGEOFF", branch.target);
            }
            Platform::Linux => {
                let _ = writeln!(output, "    adrp x16, {}", branch.target);
                let _ = writeln!(output, "    add x16, x16, :lo12:{}", branch.target);
            }
            Platform::Windows => unreachable!("AArch64 Windows codegen is unsupported"),
        }
        let _ = writeln!(output, "    br x16");
    }
    let _ = writeln!(output, "{}:", skip_label);
}

/// Splits an instruction at its first space or tab: the mnemonic and the rest.
///
/// A byte search, not `split_once(char::is_whitespace)`: the char searcher decodes every byte
/// of a line the relaxation scan visits once per branch of a 1 GB listing.
fn split_mnemonic(line: &str) -> Option<(&str, &str)> {
    let at = line.bytes().position(|byte| byte == b' ' || byte == b'\t')?;
    Some((&line[..at], &line[at + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies nearby conditional branches remain byte-for-byte compact.
    #[test]
    fn nearby_conditional_branch_is_unchanged() {
        let assembly = "    b.eq target\n    nop\ntarget:\n".to_string();
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        assert_eq!(relax_conditional_branches(assembly.clone(), target), assembly);
    }

    /// Verifies a distant condition-code branch uses a register-free branch island.
    #[test]
    fn distant_condition_branch_is_relaxed() {
        let mut assembly = "    b.eq target\n".to_string();
        assembly.push_str(&"    nop\n".repeat(CONDITIONAL_SOURCE_DISTANCE / 8 + 2));
        assembly.push_str("target:\n");
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let relaxed = relax_conditional_branches(assembly, target);
        assert!(relaxed.starts_with(
            "    b.ne L_elephc_relaxed_branch_0\n    b target\nL_elephc_relaxed_branch_0:\n"
        ));
    }

    /// Verifies bit-test operands and Linux-local label syntax survive relaxation.
    #[test]
    fn distant_bit_test_branch_preserves_operands() {
        let mut assembly = "    tbnz x4, #63, target\n".to_string();
        assembly.push_str(&"    nop\n".repeat(TEST_BIT_SOURCE_DISTANCE / 8 + 2));
        assembly.push_str("target:\n");
        let target = Target::new(Platform::Linux, Arch::AArch64);
        let relaxed = relax_conditional_branches(assembly, target);
        assert!(relaxed.starts_with(
            "    tbz x4, #63, .L_elephc_relaxed_branch_0\n    b target\n.L_elephc_relaxed_branch_0:\n"
        ));
    }

    /// Verifies a `bl` to a user label more than 128 MB of code away becomes an `x16` call, and a
    /// `b` an `x16` jump, while a nearby call and a call into the runtime keep their short form.
    #[test]
    fn distant_unconditional_branches_use_x16() {
        let filler = FAR_UNCONDITIONAL_SOURCE_DISTANCE / 4 + 2;
        let mut assembly = "    bl far_target\n    b far_target\n    bl near_target\n    bl __rt_heap_alloc\nnear_target:\n".to_string();
        assembly.push_str(&"    nop\n".repeat(filler));
        assembly.push_str("far_target:\n    ret\n");
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let relaxed = relax_conditional_branches(assembly, target);
        assert!(relaxed.starts_with(
            "    adrp x16, far_target@PAGE\n    add x16, x16, far_target@PAGEOFF\n    blr x16\n\
             \x20   adrp x16, far_target@PAGE\n    add x16, x16, far_target@PAGEOFF\n    br x16\n\
             \x20   bl near_target\n    bl __rt_heap_alloc\nnear_target:\n"
        ), "{}", &relaxed[..300]);
    }

    /// The byte-level mnemonic split accepts a tab as well as a space, and the first-byte gate
    /// lets neither `bl` nor `b` slip past nor admits look-alikes such as `blr` or `bic`.
    #[test]
    fn mnemonic_split_and_branch_gate() {
        assert_eq!(split_mnemonic("bl\tfar"), Some(("bl", "far")));
        assert_eq!(split_mnemonic("b.eq target"), Some(("b.eq", "target")));
        assert_eq!(split_mnemonic("ret"), None);
        let labels: HashMap<&str, usize> = [("far", 0)].into_iter().collect();
        let far = FAR_UNCONDITIONAL_SOURCE_DISTANCE + 1;
        assert!(far_unconditional_branch("bl\tfar", &labels, far).is_some_and(|branch| branch.links));
        assert!(far_unconditional_branch("b far", &labels, far).is_some_and(|branch| !branch.links));
        assert!(far_unconditional_branch("blr x16", &labels, far).is_none());
        assert!(far_unconditional_branch("bic x0, x0, x1", &labels, far).is_none());
        assert!(far_unconditional_branch("b far", &labels, far - 1).is_none());
    }

    /// Times the relaxation scan over a real listing: `ELEPHC_RELAX_BENCH=<file.s> cargo test
    /// --release --lib relaxation_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn relaxation_bench() {
        let Ok(path) = std::env::var("ELEPHC_RELAX_BENCH") else {
            return;
        };
        let text = std::fs::read_to_string(path).expect("listing");
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let edits = conditional_branch_relaxations(&[&text], target);
            eprintln!("{} edits in {:.2}s", edits.len(), started.elapsed().as_secs_f64());
        }
    }

    /// A listing with both relaxation kinds and plenty of plain lines, cut into pieces at every
    /// `cut`-th line.
    fn mixed_listing_pieces(cut: usize) -> (String, Vec<String>) {
        let mut assembly = "    b.eq far_cond\n    cbz x0, near\n    bl far_call\nnear:\n    tbnz x4, #63, far_cond\n".to_string();
        for index in 0..(CONDITIONAL_SOURCE_DISTANCE / 16 + 4) {
            assembly.push_str(if index % 7 == 0 { "    ; comment\n" } else { "    add x0, x0, #1\n" });
        }
        assembly.push_str("far_cond:\n    b.ne near\n");
        assembly.push_str(&"    nop\n".repeat(FAR_UNCONDITIONAL_SOURCE_DISTANCE / 4 + 2));
        assembly.push_str("far_call:\n    ret\n");
        let lines: Vec<&str> = lines_of(&assembly).collect();
        let pieces = lines.chunks(cut).map(|chunk| chunk.concat()).collect();
        (assembly, pieces)
    }

    /// The second pass reads only the possible branches the first one noted: every line is split
    /// and classified once, and a branch once more, instead of every line twice.
    #[test]
    fn the_second_pass_reads_only_possible_branches() {
        let (assembly, _) = mixed_listing_pieces(usize::MAX);
        let lines = lines_of(&assembly).count();
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        LINES_CLASSIFIED.with(|count| count.set(0));
        let edits = conditional_branch_relaxations(&[&assembly], target);
        let classified = LINES_CLASSIFIED.with(|count| count.get());
        assert_eq!(edits.len(), 4, "the far b.eq, tbnz, backward b.ne and bl are rewritten");
        assert_eq!(classified, lines + 5, "{classified} classifications for {lines} lines and 5 branches");
    }

    /// Edits are the same whether the text arrives whole or cut into pieces, and their offsets
    /// stay offsets into the concatenation.
    #[test]
    fn pieces_relax_like_the_whole_text() {
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let (assembly, _) = mixed_listing_pieces(usize::MAX);
        let whole = conditional_branch_relaxations(&[&assembly], target);
        for cut in [1, 3, 1000] {
            let (_, pieces) = mixed_listing_pieces(cut);
            let parts: Vec<&str> = pieces.iter().map(String::as_str).collect();
            let split = conditional_branch_relaxations(&parts, target);
            assert_eq!(split.len(), whole.len(), "cut {cut}");
            for (left, right) in split.iter().zip(&whole) {
                assert_eq!((left.start, left.end, &left.replacement), (right.start, right.end, &right.replacement), "cut {cut}");
            }
        }
    }

    /// Verifies non-AArch64 assembly is returned unchanged.
    #[test]
    fn other_architecture_is_unchanged() {
        let assembly = "    b.eq target\ntarget:\n".to_string();
        let target = Target::new(Platform::Linux, Arch::X86_64);
        assert_eq!(relax_conditional_branches(assembly.clone(), target), assembly);
    }

    /// Scans a listing the way the fallback path does, for table comparisons.
    fn scan_tables(pieces: &[&str]) -> (HashMap<String, usize>, Vec<usize>) {
        let mut labels: HashMap<String, usize> = HashMap::default();
        let mut candidates = Vec::new();
        let mut source_offset = 0usize;
        for line in pieces.iter().flat_map(|piece| lines_of(piece)) {
            match classify(line) {
                Line::Label(label) => {
                    if relax_symbol_name(label) {
                        labels.insert(label.to_string(), source_offset);
                    }
                }
                Line::Instruction(trimmed) => {
                    if relax_may_be_branch(trimmed) {
                        candidates.push(source_offset);
                    }
                }
                Line::Other => {}
            }
            source_offset += line.len();
        }
        (labels, candidates)
    }

    /// The emitter's recorded table matches a scan of the text it produced, across every writer
    /// that can append labels or branches: `label`, `label_global`, `label_shared`, `raw`,
    /// `append_text`, an out-of-line scope, and a rolled-back region.
    #[test]
    fn emitter_table_matches_the_scanned_listing() {
        use crate::codegen_support::emit::Emitter;
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new(target);
        emitter.collect_relaxation();
        emitter.label("Lfirst");
        emitter.instruction("b.eq Llast");
        emitter.instruction("nop");
        emitter.label_global("fn_entry");
        emitter.instruction("bl fn_entry");
        emitter.label_shared("shared_entry");
        emitter.raw("Lraw:\n    cbz x0, Lfirst\n");
        emitter.append_block("Lblock:\n    b.eq Lraw\n");
        emitter.append_text("Lapp:\n    tbnz x1, #1, Lraw\n");
        let scope = emitter.begin_out_of_line();
        emitter.label("Lool");
        emitter.instruction("b Lool");
        emitter.end_out_of_line(scope);
        let mark = emitter.checkpoint();
        emitter.label("Lrolled");
        emitter.instruction("b Lrolled");
        emitter.rollback_to(mark);
        emitter.label("Llast");
        let (spilled, text, scan) = emitter.finish().expect("assembly");
        assert!(spilled.is_none());
        let scan = scan.expect("the emitter recorded its labels and branches");
        let (scanned_labels, scanned_branches) = scan_tables(&[&text]);
        let table_labels: HashMap<String, usize> = scan
            .labels()
            .map(|(name, offset)| (name.to_string(), offset as usize))
            .collect();
        assert_eq!(table_labels, scanned_labels);
        let table_branches: Vec<usize> =
            scan.branch_offsets().map(|offset| offset as usize).collect();
        assert_eq!(table_branches, scanned_branches);
    }

    /// A shared body replayed after the rollback that produced it still records its labels and
    /// branch lines. The replay used to write straight into the buffer, so a far conditional
    /// branch inside `_eir_shared_mixed_to_string` kept its short encoding and the Symfony demo
    /// assembler failed with `fixup value out of range`.
    #[test]
    fn shared_body_replay_records_its_labels_and_branches() {
        use crate::codegen_support::emit::Emitter;
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new(target);
        emitter.collect_relaxation();
        emitter.emit_content_shared("shared_entry", "@helper key=", "@endhelper", |emitter| {
            emitter.label_global("shared_entry");
            emitter.instruction("cbz x0, Lbody");
            emitter.label("Lbody");
            emitter.instruction("b.eq shared_entry");
        });
        let (spilled, text, scan) = emitter.finish().expect("assembly");
        assert!(spilled.is_none());
        let scan = scan.expect("the emitter recorded its labels and branches");
        let (scanned_labels, scanned_branches) = scan_tables(&[&text]);
        let table_labels: HashMap<String, usize> = scan
            .labels()
            .map(|(name, offset)| (name.to_string(), offset as usize))
            .collect();
        assert_eq!(table_labels, scanned_labels);
        let table_branches: Vec<usize> =
            scan.branch_offsets().map(|offset| offset as usize).collect();
        assert_eq!(table_branches, scanned_branches);
    }

    /// A supplied table no longer suppresses the text scan by default. An empty table is the
    /// shape a recorder with a hole leaves; the far branches must still be relaxed.
    #[test]
    fn default_relaxation_ignores_an_incomplete_table() {
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let (assembly, _) = mixed_listing_pieces(usize::MAX);
        let empty = RelaxScan::default();
        let edits = conditional_branch_relaxations_with(&[&assembly], target, Some(&empty));
        let scanned = conditional_branch_relaxations(&[&assembly], target);
        assert_eq!(edits.len(), 4, "the scan still finds every far branch");
        assert_eq!(edits.len(), scanned.len());
        for (left, right) in edits.iter().zip(&scanned) {
            assert_eq!((left.start, left.end), (right.start, right.end));
        }
    }

    /// A worker chunk records while it emits and the merge shifts its entries by the chunk's
    /// base; the merged table must equal a scan of the concatenation.
    #[test]
    fn a_worker_chunk_merges_its_table_at_the_chunk_base() {
        use crate::codegen_support::emit::Emitter;
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut main = Emitter::new(target);
        main.collect_relaxation();
        main.label("Lmain");
        main.instruction("b.eq Lworker");
        let mut worker = main.fresh();
        worker.label("Lworker");
        worker.instruction("cbz x0, Lworker");
        let worker_scan = worker.take_relax_scan();
        let worker_text = worker.output();
        main.append_scanned_block(&worker_text, worker_scan);
        main.label("Ltail");
        main.instruction("b Lmain");
        let (spilled, text, scan) = main.finish().expect("assembly");
        assert!(spilled.is_none());
        let scan = scan.expect("the main emitter recorded its table");
        let (scanned_labels, scanned_branches) = scan_tables(&[&text]);
        let table_labels: HashMap<String, usize> = scan
            .labels()
            .map(|(name, offset)| (name.to_string(), offset as usize))
            .collect();
        assert_eq!(table_labels, scanned_labels);
        let table_branches: Vec<usize> =
            scan.branch_offsets().map(|offset| offset as usize).collect();
        assert_eq!(table_branches, scanned_branches);
    }

    /// The table path classifies only the recorded branch lines; the removed full scan used to
    /// classify every line of the listing.
    #[test]
    fn the_table_path_reads_only_branch_lines() {
        use crate::codegen_support::emit::Emitter;
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new(target);
        emitter.collect_relaxation();
        for _ in 0..1_000 {
            emitter.instruction("nop");
        }
        emitter.label("Ltarget");
        emitter.instruction("b.eq Ltarget");
        let (spilled, text, scan) = emitter.finish().expect("assembly");
        assert!(spilled.is_none());
        let scan = scan.expect("the emitter recorded its table");
        LINES_CLASSIFIED.with(|count| count.set(0));
        let edits = conditional_branch_relaxations_table(&[&text], target, Some(&scan));
        let classified = LINES_CLASSIFIED.with(std::cell::Cell::get);
        assert_eq!(classified, 1, "the table path classified {classified} lines");
        assert!(edits.is_empty(), "a near branch needs no edit");
    }

    /// The recorded offsets stay absolute across a spill: the table matches a scan of
    /// `prefix + text`, with the prefix read back from disk.
    #[test]
    fn emitter_table_offsets_survive_a_spill() {
        use crate::codegen_support::emit::Emitter;
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let path = std::env::temp_dir().join(format!(
            "elephc-relax-spill-{}-{}.s",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut emitter = Emitter::new(target);
        emitter.enable_spill(&path).expect("spill file");
        emitter.collect_relaxation();
        emitter.label("Lbefore");
        for _ in 0..20_000 {
            emitter.instruction("nop");
        }
        emitter.spill_completed_text();
        emitter.label("Lafter");
        emitter.instruction("b Lafter");
        // A rollback after the spill must not forget the entries already in the spilled prefix:
        // its checkpoint is a position in the fresh buffer, which is numerically tiny.
        let mark = emitter.checkpoint();
        emitter.label("Lrolled");
        emitter.instruction("b Lrolled");
        emitter.rollback_to(mark);
        emitter.label("Lkept");
        emitter.instruction("b Lkept");
        let (spilled, text, scan) = emitter.finish().expect("assembly");
        let spilled = spilled.expect("the buffer crossed the test spill threshold");
        let prefix = std::fs::read_to_string(&spilled.path).expect("spilled prefix");
        let _ = std::fs::remove_file(&spilled.path);
        let scan = scan.expect("the emitter recorded its labels and branches");
        let (scanned_labels, scanned_branches) = scan_tables(&[&prefix, &text]);
        let table_labels: HashMap<String, usize> = scan
            .labels()
            .map(|(name, offset)| (name.to_string(), offset as usize))
            .collect();
        assert_eq!(table_labels, scanned_labels);
        let table_branches: Vec<usize> =
            scan.branch_offsets().map(|offset| offset as usize).collect();
        assert_eq!(table_branches, scanned_branches);
    }
}

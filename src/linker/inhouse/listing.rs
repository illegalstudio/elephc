//! Purpose:
//! Assembles a whole user listing with the in-tree assembler, cutting it into objects itself,
//! instead of having `asm_split` analyze every line of it first.
//!
//! Called from:
//! - `crate::linker::assemble_parallel()` (macOS AArch64 with the in-tree assembler).
//!
//! Key details:
//! - `asm_split` reads the whole listing up front -- every label definition, every reference,
//!   every conditional branch -- to know where it may cut and which labels a cut forces to become
//!   symbols. On the Symfony demo that analysis was about 107 G instructions per build, beside an
//!   assembler that reads every line again anyway. Here the assembler's own pass learns it: each
//!   slice is assembled on its own, and the slices are joined afterwards.
//! - Cuts are looked for only near N even byte offsets: a top-level non-temporary label at column
//!   0 that control cannot fall into (the previous meaningful line is `ret`, `b`, `br`, `brk`, data
//!   or a section change), with the `.align`/`.globl`/comment lines that introduce it moved into
//!   the next slice, as `asm_split` does.
//! - What the up-front analysis guaranteed is CHECKED instead: a conditional branch or numeric
//!   label that a cut separates leaves its slice with an unresolved short branch (refused), an
//!   `A - B` across a cut is refused, a label defined twice is refused, and every slice must have
//!   started in the section the previous one ended in. Any refusal hands the whole listing back to
//!   `asm_split` unchanged.
//! - Joining: a reference whose label another slice defines makes that label a symbol. An
//!   assembler temporary (`L...`) is renamed with `asm_split`'s promoted prefix in every slice and
//!   published `.private_extern`; any other label is published `.private_extern` under its name.
//!   The file-global visibility footer is applied to whichever slice defines each name.

use super::*;

/// Where a listing is cut, decided without reading it whole.
pub(crate) struct ListingPlan<'a> {
    /// The listing without its visibility footer.
    body: &'a str,
    /// Names the visibility footer marks `.private_extern`.
    footer_names: Vec<&'a str>,
    /// Byte offset of each slice's first line in `body`; the first is 0.
    starts: Vec<usize>,
    /// The section in effect where each slice starts, as found by the plan; checked against the
    /// section the previous slice really ended in.
    start_sections: Vec<Sect>,
}

impl ListingPlan<'_> {
    /// Number of slices.
    pub(crate) fn slices(&self) -> usize {
        self.starts.len()
    }

    /// The byte range of `body` that slice `slice` covers.
    fn range(&self, slice: usize) -> std::ops::Range<usize> {
        let end = self.starts.get(slice + 1).copied().unwrap_or(self.body.len());
        self.starts[slice]..end
    }
}

/// Cuts `source` into at most `slices` pieces at legal boundaries near even byte offsets, or
/// `None` when it should not be split (too small to need it, or no legal cut found).
pub(crate) fn plan_listing(source: &str, slices: usize) -> Option<ListingPlan<'_>> {
    let marker = super::super::asm_split::VISIBILITY_FOOTER_MARKER;
    let (body, footer) = match memchr::memmem::rfind(source.as_bytes(), marker.as_bytes()) {
        // The marker opens its own line.
        Some(at) => {
            let line_start = source[..at].rfind('\n').map_or(0, |newline| newline + 1);
            (&source[..line_start], &source[line_start..])
        }
        None => (source, ""),
    };
    let footer_names = footer
        .lines()
        .filter_map(|line| {
            let line = line.trim_ascii();
            line.strip_prefix(".private_extern ")
                .or_else(|| line.strip_prefix(".hidden "))
                .map(str::trim_ascii)
        })
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    let sections = section_changes(body);
    let section_at = |offset: usize| match sections.partition_point(|(at, _)| *at < offset) {
        0 => Sect::Text,
        position => sections[position - 1].1,
    };
    let mut starts = vec![0usize];
    if slices > 1 {
        for part in 1..slices {
            let target = body.len() / slices * part;
            let floor = *starts.last().expect("starts holds the first slice");
            if let Some(cut) = cut_near(body, target, &section_at).filter(|&cut| cut > floor) {
                starts.push(cut);
            }
        }
    }
    if starts.len() < 2 {
        return None;
    }
    let start_sections = starts.iter().map(|&start| section_at(start)).collect();
    Some(ListingPlan { body, footer_names, starts, start_sections })
}

/// Every column-0 `.text`/`.data` line of `body`, as (byte offset, section), ascending.
///
/// Only these two sections are modelled by the in-tree assembler, which refuses anything else;
/// an indented section change it does honour is caught by the end-of-slice section check.
fn section_changes(body: &str) -> Vec<(usize, Sect)> {
    let bytes = body.as_bytes();
    let mut changes = Vec::new();
    for (pattern, sect) in [(&b"\n.text"[..], Sect::Text), (&b"\n.data"[..], Sect::Data)] {
        for at in memchr::memmem::find_iter(bytes, pattern) {
            let after = at + pattern.len();
            if matches!(bytes.get(after), None | Some(b'\n' | b'\r' | b' ' | b'\t')) {
                changes.push((at + 1, sect));
            }
        }
        if bytes.starts_with(&pattern[1..]) && matches!(bytes.get(pattern.len() - 1), None | Some(b'\n')) {
            changes.push((0, sect));
        }
    }
    changes.sort_unstable_by_key(|(at, _)| *at);
    changes
}

/// How far on either side of its target a cut is looked for before that slice is given up. A
/// slice is then at most twice this longer than an even share, which the caller budgets for.
pub(crate) const CUT_SEARCH_BYTES: usize = 16 << 20;

/// The nearest legal cut to `target`, looking forward first and then back: the start of the
/// lines introducing a top-level non-temporary label in `.text` that control cannot fall into.
fn cut_near(body: &str, target: usize, section_at: &impl Fn(usize) -> Sect) -> Option<usize> {
    let bytes = body.as_bytes();
    let target = target.min(bytes.len());
    let mut short_references = ShortReferenceCursor::new(body);
    let mut legal = |position: usize, line: &str, forward: bool| {
        opens_cuttable_label(line)
            && section_at(position) == Sect::Text
            && cannot_fall_into(body, position)
            && !short_references.straddles(introduction_start(body, position), forward)
    };
    let limit = target.saturating_add(CUT_SEARCH_BYTES).min(bytes.len());
    // Forward, from the first line beginning at or after `target`.
    let mut position = match target {
        0 => 0,
        _ => memchr::memchr(b'\n', &bytes[target..]).map_or(bytes.len(), |at| target + at + 1),
    };
    while position < limit {
        let end = memchr::memchr(b'\n', &bytes[position..]).map_or(bytes.len(), |at| position + at);
        if legal(position, &body[position..end], true) {
            return Some(introduction_start(body, position));
        }
        position = end + 1;
    }
    // Back, from the line `target` falls in.
    let floor = target.saturating_sub(CUT_SEARCH_BYTES);
    let line_start = memchr::memrchr(b'\n', &bytes[..target]).map_or(0, |newline| newline + 1);
    for (start, line) in std::iter::once((line_start, &body[line_start..memchr::memchr(b'\n', &bytes[line_start..]).map_or(bytes.len(), |at| line_start + at)]))
        .chain(lines_before(body, line_start))
    {
        if start < floor || start == 0 {
            break;
        }
        if legal(start, line, false) {
            return Some(introduction_start(body, start));
        }
    }
    None
}

/// How far apart, in source bytes, a short-range branch and its target can be once
/// `codegen::aarch64_relax` has run: it rewrites every conditional branch farther than 768 KB of
/// source into an inverse branch over an unconditional one. A margin above that.
const SHORT_REACH_BYTES: usize = 1 << 20;

/// How many candidate-cut bytes one [`ShortReferences`] scan answers for. Each scan reads this
/// span plus [`SHORT_REACH_BYTES`] on either side, so a search that rejects every candidate reads
/// the listing about twice over instead of once per candidate.
const SHORT_INDEX_SPAN: usize = 2 * SHORT_REACH_BYTES;

#[cfg(test)]
thread_local! {
    /// Source bytes read by [`ShortReferences::scan`], for the linear-cost regression test.
    static SHORT_SCAN_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every short-range reference pair in a window, as the span of source it ties together, so the
/// pairs a cut separates are found by a binary search instead of a rescan per candidate.
///
/// A pair is a conditional branch, `cbz`/`cbnz`, `tbz`/`tbnz` or `adr` and the label it names, or
/// a numeric `1f`/`1b` and its nearest definition in that direction. These have no Mach-O
/// relocation, so the pair must stay in one object: a cut at `c` separates the pair spanning
/// `lo..=hi` when `lo < c <= hi`. A shared helper reached by `b.eq` from many functions is the
/// case that makes this more than "within one function".
struct ShortReferences {
    /// The cuts this scan answers for: every pair a cut in it separates lies in the window read.
    valid: std::ops::RangeInclusive<usize>,
    /// Pair spans sorted by `lo`.
    los: Vec<usize>,
    /// `max_hi[i]`: the largest `hi` among the first `i + 1` spans.
    max_hi: Vec<usize>,
}

impl ShortReferences {
    /// Reads the window within [`SHORT_REACH_BYTES`] of the cuts `from..=to`: a pair can be no
    /// farther apart. What it misses (an unrelaxed numeric branch farther away) is still refused
    /// when its slice is assembled.
    fn scan(body: &str, from: usize, to: usize) -> Self {
        let start = from.saturating_sub(SHORT_REACH_BYTES);
        let start = if start == 0 { 0 } else { memchr::memchr(b'\n', &body.as_bytes()[start..]).map_or(body.len(), |at| start + at + 1) };
        let end = to.saturating_add(SHORT_REACH_BYTES).min(body.len());
        #[cfg(test)]
        SHORT_SCAN_BYTES.with(|bytes| bytes.set(bytes.get() + end.saturating_sub(start)));
        let mut defined: HashMap<&str, Vec<usize>> = HashMap::default();
        let mut references: Vec<(&str, usize)> = Vec::new();
        // Numeric definitions by digits, ascending; references as (digits, position, direction).
        let mut numeric_defined: HashMap<&str, Vec<usize>> = HashMap::default();
        let mut numeric_references: Vec<(&str, usize, u8)> = Vec::new();
        let mut position = start;
        while position < end {
            let line_end = body[position..].find('\n').map_or(body.len(), |at| position + at);
            let line = body[position..line_end].trim_ascii();
            if let Some(name) = line.strip_suffix(':') {
                if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
                    numeric_defined.entry(name).or_default().push(position);
                } else {
                    defined.entry(name).or_default().push(position);
                }
            } else if let Some(target) = short_branch_target(line) {
                if target.len() > 1
                    && target[..target.len() - 1].bytes().all(|byte| byte.is_ascii_digit())
                    && matches!(target.as_bytes()[target.len() - 1], b'f' | b'b')
                {
                    numeric_references.push((&target[..target.len() - 1], position, target.as_bytes()[target.len() - 1]));
                } else {
                    references.push((target, position));
                }
            } else if let Some(target) = unconditional_numeric_target(line) {
                numeric_references.push((&target[..target.len() - 1], position, target.as_bytes()[target.len() - 1]));
            }
            position = line_end + 1;
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (target, at) in references {
            for &definition in defined.get(target).into_iter().flatten() {
                spans.push((at.min(definition), at.max(definition)));
            }
        }
        // A numeric reference resolves to its nearest definition in its direction.
        for (digits, at, direction) in numeric_references {
            let Some(definitions) = numeric_defined.get(digits) else { continue };
            let after = definitions.partition_point(|&definition| definition <= at);
            let definition = match direction {
                b'f' => definitions.get(after).copied(),
                _ => definitions[..after].iter().rev().find(|&&definition| definition < at).copied(),
            };
            if let Some(definition) = definition {
                spans.push((at.min(definition), at.max(definition)));
            }
        }
        spans.sort_unstable();
        let los = spans.iter().map(|&(lo, _)| lo).collect();
        let max_hi = spans
            .iter()
            .scan(0usize, |highest, &(_, hi)| {
                *highest = (*highest).max(hi);
                Some(*highest)
            })
            .collect();
        Self { valid: from..=to, los, max_hi }
    }

    /// Whether a cut at `cut` would separate a pair. `cut` must lie in the scanned range.
    fn straddles(&self, cut: usize) -> bool {
        debug_assert!(self.valid.contains(&cut));
        match self.los.partition_point(|&lo| lo < cut) {
            0 => false,
            spans => self.max_hi[spans - 1] >= cut,
        }
    }
}

/// [`ShortReferences`] for one cut search, rescanned only when a candidate leaves the range the
/// current scan answers for: forward searches scan ahead of the candidate, backward ones behind.
struct ShortReferenceCursor<'a> {
    body: &'a str,
    index: Option<ShortReferences>,
}

impl<'a> ShortReferenceCursor<'a> {
    /// A cursor over `body` that has scanned nothing yet.
    fn new(body: &'a str) -> Self {
        Self { body, index: None }
    }

    /// Whether a cut at `cut` separates a short-range pair, scanning a new window only when the
    /// last one does not cover it (`forward` is the direction the search is moving).
    fn straddles(&mut self, cut: usize, forward: bool) -> bool {
        if !self.index.as_ref().is_some_and(|index| index.valid.contains(&cut)) {
            let (from, to) = if forward {
                (cut, cut.saturating_add(SHORT_INDEX_SPAN))
            } else {
                (cut.saturating_sub(SHORT_INDEX_SPAN), cut)
            };
            self.index = Some(ShortReferences::scan(self.body, from, to));
        }
        self.index.as_ref().expect("scanned above").straddles(cut)
    }
}

/// Whether a cut at `cut` would separate a short-range reference from its target (see
/// [`ShortReferences`]), reading only the window around it.
#[cfg(test)]
fn short_reference_straddles(body: &str, cut: usize) -> bool {
    ShortReferences::scan(body, cut, cut).straddles(cut)
}

/// The label a short-range branch or `adr` names, if the trimmed line is one.
fn short_branch_target(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    if !(bytes.starts_with(b"b.") || bytes.starts_with(b"cb") || bytes.starts_with(b"tb") || bytes.starts_with(b"adr ")) {
        return None;
    }
    let (mnemonic, operands) = line.split_once(|c: char| c.is_ascii_whitespace())?;
    if !(mnemonic.starts_with("b.") || matches!(mnemonic, "cbz" | "cbnz" | "tbz" | "tbnz" | "adr")) {
        return None;
    }
    let target = operands.rsplit(',').next()?.trim_ascii();
    let target = target.split(|c: char| c == ';' || c.is_ascii_whitespace()).next()?;
    (!target.is_empty()).then_some(target)
}

/// The numeric label (`1f`, `2b`) an unconditional `b`/`bl` names, if the trimmed line is one.
fn unconditional_numeric_target(line: &str) -> Option<&str> {
    let (mnemonic, operand) = line.split_once(|c: char| c.is_ascii_whitespace())?;
    if !matches!(mnemonic, "b" | "bl") {
        return None;
    }
    let target = operand.trim_ascii().split(|c: char| c == ';' || c.is_ascii_whitespace()).next()?;
    let digits = target.strip_suffix(['f', 'b'])?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(target)
}

/// Whether a raw line is a column-0 label a slice may start with: a plain name, not an assembler
/// temporary (`L...`) and not a numeric local.
fn opens_cuttable_label(line: &str) -> bool {
    let bytes = line.as_bytes();
    if !matches!(bytes.first(), Some(byte) if byte.is_ascii_alphabetic() || *byte == b'_') || bytes[0] == b'L' {
        return false;
    }
    let Some(name) = line.trim_ascii_end().strip_suffix(':') else {
        return false;
    };
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.'))
}

/// The lines `asm_split` moves into the next slice with the label they introduce.
fn introduces_a_label(line: &str) -> bool {
    line.is_empty()
        || line.starts_with(".align")
        || line.starts_with(".p2align")
        || line.starts_with(".globl")
        || line.starts_with(".private_extern")
        || line.starts_with(';')
        || line.starts_with("//")
        || line.starts_with('#')
}

/// The lines before the one at `position`, nearest first.
fn lines_before(body: &str, position: usize) -> impl Iterator<Item = (usize, &str)> {
    let mut end = position;
    std::iter::from_fn(move || {
        if end == 0 {
            return None;
        }
        let line_end = end - 1;
        let start = body[..line_end].rfind('\n').map_or(0, |newline| newline + 1);
        end = start;
        Some((start, &body[start..line_end]))
    })
}

/// Whether control cannot run into the line at `position` from the line before it, as
/// `asm_split::cannot_fall_through` decides.
fn cannot_fall_into(body: &str, position: usize) -> bool {
    for (_, line) in lines_before(body, position) {
        let line = line.trim_ascii();
        if introduces_a_label(line) {
            continue;
        }
        let mnemonic = line.split_ascii_whitespace().next().unwrap_or("");
        return matches!(mnemonic, "ret" | "b" | "br" | "brk")
            || line.starts_with(".quad")
            || line.starts_with(".long")
            || line.starts_with(".short")
            || line.starts_with(".byte")
            || line.starts_with(".ascii")
            || line.starts_with(".space")
            || line.starts_with(".zero")
            || line.starts_with(".comm")
            || matches!(line, ".text" | ".data" | ".bss" | ".const" | ".cstring")
            || line.starts_with(".section");
    }
    true
}

/// The start of the run of introducing lines right before the label at `position`.
fn introduction_start(body: &str, position: usize) -> usize {
    let mut start = position;
    for (line_start, line) in lines_before(body, position) {
        if !introduces_a_label(line.trim_ascii()) {
            break;
        }
        start = line_start;
    }
    start
}

/// One slice, assembled but not yet written.
///
/// Only what the join reads stays in memory: the labels, the distinct relocation targets and the
/// section the slice ended in. The section bytes and the relocations themselves (about 40 bytes
/// each, tens of millions in a large program) wait in an anonymous file until `write_slice`: with
/// every slice kept whole, the assembler's footprint grew with the listing instead of with the
/// slices in flight.
pub(crate) struct ListingSlice<'a> {
    layout: Layout<'a>,
    final_sect: Sect,
    /// Every distinct relocation target of the slice, in order of first use. The join renames a
    /// promoted temporary here, once per name, instead of in every relocation.
    names: Vec<&'a str>,
    section_sizes: [usize; 3],
    reloc_count: usize,
    spill: std::fs::File,
}

/// Bytes of one spilled relocation: offset, addend, name slot, section, type, pc-relative, length.
const SPILLED_RELOC_BYTES: usize = 24;

/// An unlinked file that holds a slice's section bytes and relocations; it disappears with the
/// process however the build ends.
fn anonymous_spill() -> std::io::Result<std::fs::File> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "elephc-slice-{}-{}.spill",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
    let _ = std::fs::remove_file(&path);
    Ok(file)
}

fn spill_error(error: std::io::Error) -> Unsupported {
    Unsupported(format!("slice spill: {error}"))
}

/// Moves an assembled slice's bytes and relocations to an anonymous file.
fn spill_slice<'a>(assembled: Assembled<'a>) -> Result<ListingSlice<'a>> {
    use std::io::Write;
    let Assembled { layout, sections, relocs, final_sect } = assembled;
    let spill = anonymous_spill().map_err(spill_error)?;
    let mut names: Vec<&'a str> = Vec::new();
    let mut slot_of: HashMap<&'a str, u32> = HashMap::default();
    let mut writer = std::io::BufWriter::with_capacity(1 << 20, &spill);
    for section in &sections {
        writer.write_all(section).map_err(spill_error)?;
    }
    let section_sizes = sections.each_ref().map(Vec::len);
    drop(sections);
    let reloc_count = relocs.len();
    for reloc in &relocs {
        let slot = *slot_of.entry(reloc.target).or_insert_with(|| {
            names.push(reloc.target);
            (names.len() - 1) as u32
        });
        let mut record = [0u8; SPILLED_RELOC_BYTES];
        record[0..8].copy_from_slice(&reloc.offset.to_le_bytes());
        record[8..16].copy_from_slice(&reloc.addend.to_le_bytes());
        record[16..20].copy_from_slice(&slot.to_le_bytes());
        record[20] = reloc.sect as u8; // 0 text, 1 data, 2 call-site table
        record[21] = reloc.r_type;
        record[22] = u8::from(reloc.r_pcrel);
        record[23] = reloc.r_length;
        writer.write_all(&record).map_err(spill_error)?;
    }
    writer.flush().map_err(spill_error)?;
    drop(writer);
    Ok(ListingSlice { layout, final_sect, names, section_sizes, reloc_count, spill })
}

/// The text one slice is assembled from: its restated section prologue and its body.
fn slice_input<'a>(plan: &ListingPlan<'a>, slice: usize) -> [&'a str; 2] {
    let range = plan.range(slice);
    let body = &plan.body[range];
    let mut prologue = String::new();
    if slice > 0 {
        // As `asm_split::slice_prologue`: restate the section (HAZARD 4) and its alignment unless
        // the slice opens with its own (HAZARD 3).
        let sect = plan.start_sections[slice];
        prologue.push_str(match sect {
            Sect::Text => ".text\n",
            // A slice never starts inside the call-site table: it is cut at labels of the text.
            Sect::Data | Sect::NumSite => ".data\n",
        });
        let opening = body.lines().map(str::trim_ascii).find(|line| !line.is_empty()).unwrap_or("");
        if !opening.starts_with(".align") && !opening.starts_with(".p2align") {
            prologue.push_str(match sect {
                Sect::Text => ".p2align 2\n",
                Sect::Data | Sect::NumSite => ".p2align 3\n",
            });
        }
    }
    [leak_str(prologue), body]
}

/// Assembles slice `slice` of `plan` on its own.
pub(crate) fn assemble_slice<'a>(plan: &ListingPlan<'a>, slice: usize) -> Result<ListingSlice<'a>> {
    let parts = slice_input(plan, slice);
    spill_slice(assemble_one_pass(&parts, Names::IDENTITY)?)
}

/// A string kept for the life of the process: a slice's prologue and a promoted name live in
/// layouts that borrow the listing for its own lifetime. A build makes a few dozen of them.
fn leak_str(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

impl ListingSlice<'_> {
    /// What the slice holds on disk until it is written (section bytes, relocations) and what it
    /// keeps in memory (distinct relocation targets, labels).
    pub(crate) fn retained(&self) -> (usize, usize, usize, usize) {
        (
            self.section_sizes.iter().sum(),
            self.reloc_count,
            self.names.len(),
            self.layout.labels.len(),
        )
    }
}

/// What joining the slices had to do, for the `--timings` note.
pub(crate) struct JoinSummary {
    pub(crate) promoted: usize,
    pub(crate) published: usize,
}

/// Writes one joined slice's object.
pub(crate) fn write_slice(slice: ListingSlice<'_>) -> Result<Vec<u8>> {
    use std::io::{Read, Seek};
    let ListingSlice { layout, names, section_sizes, reloc_count, spill, .. } = slice;
    let mut reader = std::io::BufReader::with_capacity(1 << 20, &spill);
    reader.rewind().map_err(spill_error)?;
    let mut sections: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (section, size) in sections.iter_mut().zip(section_sizes) {
        section.resize(size, 0);
        reader.read_exact(section).map_err(spill_error)?;
    }
    let mut relocs: Vec<PendingReloc<'_>> = Vec::with_capacity(reloc_count);
    let mut record = [0u8; SPILLED_RELOC_BYTES];
    for _ in 0..reloc_count {
        reader.read_exact(&mut record).map_err(spill_error)?;
        let slot = u32::from_le_bytes(record[16..20].try_into().expect("four bytes")) as usize;
        relocs.push(PendingReloc {
            sect: match record[20] {
                0 => Sect::Text,
                1 => Sect::Data,
                2 => Sect::NumSite,
                other => return Err(Unsupported(format!("slice spill: unknown section {other} in a relocation"))),
            },
            offset: u64::from_le_bytes(record[0..8].try_into().expect("eight bytes")),
            target: names[slot],
            addend: i64::from_le_bytes(record[8..16].try_into().expect("eight bytes")),
            r_type: record[21],
            r_pcrel: record[22] != 0,
            r_length: record[23],
        });
    }
    drop(reader);
    drop(spill);
    write_object(&layout, sections, relocs)
}

/// Joins independently assembled slices: checks they agree, makes every cross-slice reference
/// a symbol and applies the visibility footer. Each joined slice is then written on its own
/// (`write_slice`).
pub(crate) fn join_slices<'a>(
    plan: &ListingPlan<'a>,
    mut slices: Vec<ListingSlice<'a>>,
) -> Result<(Vec<ListingSlice<'a>>, JoinSummary)> {
    for slice in 1..slices.len() {
        if slices[slice - 1].final_sect != plan.start_sections[slice] {
            return Err(Unsupported(format!("slice {slice} starts in another section than the previous ended in")));
        }
    }
    let mut definer: HashMap<&'a str, usize> = HashMap::default();
    for (index, slice) in slices.iter().enumerate() {
        for name in slice.layout.labels.keys() {
            if definer.insert(name, index).is_some() {
                return Err(Unsupported(format!("label {name} defined in two slices")));
            }
        }
        for (name, _, _) in &slice.layout.commons {
            definer.entry(name).or_insert(index);
        }
    }
    for name in &plan.footer_names {
        if let Some(&index) = definer.get(name) {
            slices[index].layout.exported.insert(name, true);
        }
    }
    let mut promoted: HashMap<&'a str, &'a str> = HashMap::default();
    let mut published = 0usize;
    for index in 0..slices.len() {
        for name_index in 0..slices[index].names.len() {
            let target = slices[index].names[name_index];
            if slices[index].layout.labels.contains_key(target) || promoted.contains_key(target) {
                continue;
            }
            let Some(&owner) = definer.get(target) else {
                continue;
            };
            if owner == index {
                continue;
            }
            if target.as_bytes().first() == Some(&b'L') {
                let renamed = leak_str(format!("{}{target}", super::super::asm_split::PROMOTED_PREFIX));
                if definer.contains_key(renamed) {
                    return Err(Unsupported(format!("promoted name {renamed} already defined")));
                }
                promoted.insert(target, renamed);
            } else if !slices[owner].layout.exported.contains_key(target) {
                slices[owner].layout.exported.insert(target, true);
                published += 1;
            }
        }
    }
    for (&original, &renamed) in &promoted {
        let owner = definer[original];
        let layout = &mut slices[owner].layout;
        let place = layout.labels.remove(original).expect("the owner defines the promoted label");
        layout.define(renamed, place);
        layout.exported.insert(renamed, true);
    }
    if !promoted.is_empty() {
        for slice in &mut slices {
            for name in &mut slice.names {
                if let Some(&renamed) = promoted.get(*name) {
                    *name = renamed;
                }
            }
        }
    }
    Ok((slices, JoinSummary { promoted: promoted.len(), published }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listing of `functions` functions calling each other and sharing a temporary, with data
    /// and a visibility footer: big enough for several cuts.
    fn listing(functions: usize) -> String {
        let mut text = String::new();
        for index in 0..functions {
            text.push_str(&format!(".p2align 2\n.globl _f{index}\n_f{index}:\n"));
            text.push_str("    mov x0, #1\n    cbz x0, Ldone_");
            text.push_str(&format!("{index}\n"));
            text.push_str(&format!("    bl _f{}\n", (index + 1) % functions));
            text.push_str("    adrp x9, Lshared@PAGE\n    add x9, x9, Lshared@PAGEOFF\n");
            text.push_str(&format!("    b _local{}\n", (index + 3) % functions));
            text.push_str(&format!("Ldone_{index}:\n    ret\n"));
            text.push_str(&format!("_local{index}:\n    ret\n"));
        }
        text.push_str(".data\n.p2align 3\nLshared:\n    .quad _f0\n    .quad 7\n");
        text.push_str(&format!("{}\n.private_extern _f1\n", super::super::super::asm_split::VISIBILITY_FOOTER_MARKER));
        text
    }

    /// Assembles every slice of a real listing (`ELEPHC_TEST_LISTING`) with the in-tree assembler and
    /// with the system `as`, and reports the slices whose objects differ byte for byte. The objects are
    /// not expected to be identical: `as` adds an `ltmp0` section-start symbol and rewrites a reference to
    /// an intra-section `L` label as the enclosing symbol plus an addend, where the in-tree assembler keeps
    /// the `L` label as a local symbol. Section contents and sizes are identical; compare them with
    /// `otool -s` / `size -m` on the kept objects. The test therefore reports and does not assert:
    /// `ELEPHC_TEST_LISTING=<file.s> cargo test --release --lib slices_match_system_as -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn slices_match_system_as() {
        let Ok(path) = std::env::var("ELEPHC_TEST_LISTING") else { return };
        let source = std::fs::read_to_string(&path).expect("listing");
        let plan = plan_listing(&source, 12).expect("the listing is cut");
        let dir = std::env::temp_dir().join(format!("elephc-slice-vs-as-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut different = Vec::new();
        for slice in 0..plan.slices() {
            let parts = slice_input(&plan, slice);
            let ours = match assemble_one_pass(&parts, Names::IDENTITY) {
                Ok(assembled) => write_object(&assembled.layout, assembled.sections, assembled.relocs).expect("object"),
                Err(Unsupported(reason)) => panic!("slice {slice} refused: {reason}"),
            };
            let text = dir.join(format!("slice{slice}.s"));
            std::fs::write(&text, format!("{}{}", parts[0], parts[1])).unwrap();
            let theirs_path = dir.join(format!("slice{slice}.o"));
            let status = std::process::Command::new("as").args(["-arch", "arm64", "-o"]).arg(&theirs_path).arg(&text).status().unwrap();
            assert!(status.success(), "as failed on slice {slice}");
            let theirs = std::fs::read(&theirs_path).unwrap();
            let first = ours.iter().zip(&theirs).position(|(a, b)| a != b);
            eprintln!("slice {slice}: {} bytes ours, {} theirs, first difference {first:?}", ours.len(), theirs.len());
            if ours != theirs {
                std::fs::write(dir.join(format!("slice{slice}.ours.o")), &ours).unwrap();
                different.push(slice);
            } else {
                let _ = std::fs::remove_file(&text);
                let _ = std::fs::remove_file(&theirs_path);
            }
        }
        eprintln!("slices differing from system as: {different:?} (kept in {})", dir.display());
    }

    /// A listing whose functions each record a numeric call site in `__DATA,__numsite`, so the
    /// third section and its relocations (two relocated words per site) are present.
    fn numsite_listing(functions: usize) -> String {
        let mut text = String::new();
        for index in 0..functions {
            text.push_str(&format!(".p2align 2\n.globl _f{index}\n_f{index}:\n    bl _f{}\n", (index + 1) % functions));
            text.push_str(&format!("Lret{index}:\n.pushsection __DATA,__numsite,regular,live_support\n.p2align 3\n"));
            text.push_str(&format!("    .quad Lret{index}\n    .quad Lrecord\n.popsection\n    ret\n"));
        }
        text.push_str(".data\n.p2align 3\nLrecord:\n    .quad _f0\n");
        text
    }

    /// The call-site table survives the spill file: same object as from memory, and the table
    /// is really there (its relocations carry section 2).
    #[test]
    fn spilled_slice_keeps_the_numeric_call_site_table() {
        let text = numsite_listing(40);
        let resident = assemble_one_pass(&[text.as_str()], Names::IDENTITY).expect("assembles");
        assert!(resident.sections[2].len() >= 40 * 16 && resident.relocs.iter().any(|reloc| reloc.sect == Sect::NumSite));
        let expected = write_object(&resident.layout, resident.sections, resident.relocs).expect("writes");
        let spilled = spill_slice(assemble_one_pass(&[text.as_str()], Names::IDENTITY).expect("assembles")).expect("spills");
        assert_eq!(spilled.section_sizes[2], 40 * 16);
        assert_eq!(write_slice(spilled).expect("writes"), expected);
    }

    /// A slice that went through the spill file writes the very object it would have written from
    /// memory, and keeps no bytes or relocations resident meanwhile.
    #[test]
    fn spilled_slice_writes_the_same_object_as_the_resident_one() {
        let text = listing(40);
        let body = text.split(super::super::super::asm_split::VISIBILITY_FOOTER_MARKER).next().unwrap();
        let resident = assemble_one_pass(&[body], Names::IDENTITY).expect("assembles");
        let expected = write_object(&resident.layout, resident.sections, resident.relocs).expect("writes");
        let spilled = spill_slice(assemble_one_pass(&[body], Names::IDENTITY).expect("assembles")).expect("spills");
        let (bytes, relocs, names, _) = spilled.retained();
        assert!(bytes > 0 && relocs > 0 && names > 0 && names < relocs, "names are deduplicated: {names} for {relocs}");
        assert_eq!(write_slice(spilled).expect("writes"), expected);
    }

    /// The plan cuts only before a top-level label nothing falls into, keeping its introducing
    /// lines with it, and never inside `.data`.
    #[test]
    fn cuts_open_labels_control_cannot_fall_into() {
        let text = listing(40);
        let plan = plan_listing(&text, 4).expect("a listing this size is cut");
        assert!(plan.slices() > 1);
        for (slice, &start) in plan.starts.iter().enumerate().skip(1) {
            let rest = &plan.body[start..];
            // The introducing lines come with the label, which is a plain top-level one.
            let label = rest.lines().find(|line| !introduces_a_label(line.trim_ascii())).unwrap();
            assert!(opens_cuttable_label(label), "cut at {:?}", &rest[..40.min(rest.len())]);
            assert!(cannot_fall_into(plan.body, start), "control falls into the cut at {start}");
            assert_eq!(plan.start_sections[slice], Sect::Text);
        }
        assert_eq!(plan.footer_names, vec!["_f1"]);
    }

    /// Slices assembled on their own and joined: a temporary referenced across a cut is promoted
    /// in every slice, a plain label is published, the footer is applied, and the whole thing
    /// produces one object per slice.
    #[test]
    fn joined_slices_resolve_cross_slice_references() {
        let text = listing(40);
        let plan = plan_listing(&text, 4).expect("cut");
        let slices = (0..plan.slices()).map(|slice| assemble_slice(&plan, slice)).collect::<Result<Vec<_>>>().expect("assembles");
        let (joined, summary) = join_slices(&plan, slices).expect("joins");
        let objects = joined.into_iter().map(write_slice).collect::<Result<Vec<_>>>().expect("writes");
        assert_eq!(objects.len(), plan.slices());
        assert!(summary.promoted >= 1, "Lshared lives in the last slice and is referenced from all");
    }

    /// A program cut into objects here, linked and run, behaves as the same listing assembled
    /// whole by `as`: calls between slices, a branch to a temporary another slice defines
    /// (promoted), data in the last slice pointing at code in the first, a function pointer
    /// called through it, and the visibility footer.
    #[test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn a_cut_program_runs_like_the_whole_one() {
        let mut text = String::from(".p2align 2\nLhelper:\n    add x0, x0, #1\n    ret\n");
        for index in 0..60 {
            text.push_str(&format!(".p2align 2\n.globl _f{index}\n_f{index}:\n"));
            text.push_str("    stp x29, x30, [sp, #-16]!\n");
            text.push_str(&format!("    mov x0, #{index}\n    bl Lhelper\n"));
            text.push_str("    ldp x29, x30, [sp], #16\n    ret\n");
        }
        text.push_str(".p2align 2\n.globl _main\n_main:\n    stp x29, x30, [sp, #-32]!\n");
        text.push_str("    bl _f3\n    mov x19, x0\n    bl _f50\n    add x19, x19, x0\n");
        text.push_str("    adrp x9, Ltable@PAGE\n    add x9, x9, Ltable@PAGEOFF\n    ldr x10, [x9, #8]\n");
        text.push_str("    blr x10\n    add x0, x19, x0\n    ldp x29, x30, [sp], #32\n    ret\n");
        text.push_str(".data\n.p2align 3\nLtable:\n    .quad 0\n    .quad _f7\n");
        text.push_str(&format!("{}\n.private_extern _f1\n", super::super::super::asm_split::VISIBILITY_FOOTER_MARKER));

        let plan = plan_listing(&text, 4).expect("cut");
        assert!(plan.slices() > 2, "the program spans several objects");
        let slices = (0..plan.slices()).map(|slice| assemble_slice(&plan, slice)).collect::<Result<Vec<_>>>().expect("assembles");
        let (joined, summary) = join_slices(&plan, slices).expect("joins");
        let objects = joined.into_iter().map(write_slice).collect::<Result<Vec<_>>>().expect("writes");
        assert!(summary.promoted >= 1, "Lhelper is promoted");

        let dir = std::env::temp_dir().join(format!("elephc-listing-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ours = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            let path = dir.join(format!("slice{index}.o"));
            std::fs::write(&path, object).unwrap();
            ours.push(path);
        }
        let source = dir.join("whole.s");
        std::fs::write(&source, &text).unwrap();
        let theirs = dir.join("whole.o");
        let status = std::process::Command::new("as").args(["-arch", "arm64", "-o"]).arg(&theirs).arg(&source).status().unwrap();
        assert!(status.success());
        let mut codes = Vec::new();
        for (inputs, exe) in [(ours, dir.join("ours")), (vec![theirs], dir.join("theirs"))] {
            let link = std::process::Command::new("cc").args(&inputs).arg("-o").arg(&exe).output().unwrap();
            assert!(link.status.success(), "link: {}", String::from_utf8_lossy(&link.stderr));
            codes.push(std::process::Command::new(&exe).status().unwrap().code());
        }
        let _ = std::fs::remove_dir_all(&dir);
        // f3 + f50 + f7, each `index + 1`.
        assert_eq!(codes[0], Some(4 + 51 + 8));
        assert_eq!(codes[0], codes[1]);
    }

    /// No cut separates a short-range branch from its target -- a temporary, or a shared global
    /// helper several functions reach with `b.eq` -- so every slice the plan makes assembles.
    #[test]
    fn cuts_keep_short_branches_with_their_targets() {
        // Six independent groups: inside one, every function reaches the group's shared helper
        // with `b.eq` and the group's tail with `cbz`, so a cut there separates a pair. Only the
        // boundaries between groups are legal, which is what the plan must find.
        let mut text = String::new();
        for group in 0..6 {
            for index in 0..50 {
                let name = format!("{group}_{index}");
                text.push_str(&format!(".p2align 2\n.globl _f{name}\n_f{name}:\n    cmp x0, #1\n    b.eq _shared{group}\n"));
                if index % 10 == 0 {
                    text.push_str(&format!("    cbz x0, Ltail{group}\n"));
                }
                text.push_str("    ret\n");
                if index == 25 {
                    text.push_str(&format!(".p2align 2\n.globl _shared{group}\n_shared{group}:\n    mov x0, #0\n    ret\n"));
                }
            }
            text.push_str(&format!("Ltail{group}:\n    ret\n"));
        }
        let plan = plan_listing(&text, 6).expect("the group boundaries are legal cuts");
        assert!(plan.slices() > 1, "the listing is cut");
        for &start in &plan.starts[1..] {
            assert!(!short_reference_straddles(plan.body, start), "a cut at {start} splits a pair");
        }
        for slice in 0..plan.slices() {
            assert!(assemble_slice(&plan, slice).is_ok(), "slice {slice} has a branch it cannot reach");
        }
        // The window check itself, on a cut that would split the helper from its callers.
        let helper = text.find(".p2align 2\n.globl _shared0").unwrap();
        assert!(short_reference_straddles(&text, helper));
    }

    /// A listing whose search offsets fall inside a multi-byte character (a readable listing
    /// carries PHP names raw) is cut and scanned without a char-boundary panic.
    #[test]
    fn non_ascii_text_at_a_search_offset_does_not_panic() {
        let section_at = |_: usize| Sect::Text;
        let body = format!("{}\n.p2align 2\n.globl _f\n_f:\n    ret\n", "é".repeat(8));
        for target in 0..body.len() {
            let _ = cut_near(&body, target, &section_at);
        }
        let wide = "é".repeat(SHORT_REACH_BYTES);
        for from in [SHORT_REACH_BYTES + 1, SHORT_REACH_BYTES + 3] {
            let _ = ShortReferences::scan(&wide, from, from);
        }
    }

    /// A search that rejects every candidate reads the listing a bounded number of times, not
    /// once per candidate: every function here reaches the next one with `b.eq`, so no cut is
    /// legal. Rescanning the 2 MB window per candidate made the REPL host's cold build take
    /// minutes. The index answers like the per-cut window check.
    #[test]
    fn rejecting_every_candidate_reads_the_listing_a_bounded_number_of_times() {
        let mut text = String::new();
        let mut index = 0;
        while text.len() < 5 << 20 {
            text.push_str(&format!(
                ".p2align 2\n.globl _f{index}\n_f{index}:\n    cmp x0, #1\n    b.eq _f{}\n    ret\n",
                index + 1
            ));
            index += 1;
        }
        text.push_str(&format!(".p2align 2\n.globl _f{index}\n_f{index}:\n    ret\n"));
        SHORT_SCAN_BYTES.with(|bytes| bytes.set(0));
        assert!(plan_listing(&text, 3).is_none(), "every cut splits a b.eq from its target");
        let scanned = SHORT_SCAN_BYTES.with(|bytes| bytes.get());
        assert!(
            scanned <= 6 * text.len(),
            "scanned {scanned} bytes for a {} byte listing",
            text.len()
        );

        // The index and the per-cut window agree on every candidate near a mixed region.
        let mut mixed = String::new();
        for index in 0..400 {
            mixed.push_str(&format!(".p2align 2\n_g{index}:\n    cmp x0, #1\n"));
            match index % 4 {
                0 => mixed.push_str(&format!("    b.eq _g{}\n", index + 2)),
                1 => mixed.push_str("    cbz x0, 1f\n    ret\n1:\n"),
                2 => mixed.push_str("2:\n    nop\n    b 2b\n"),
                _ => {}
            }
            mixed.push_str("    ret\n");
        }
        let index = ShortReferences::scan(&mixed, 0, mixed.len());
        for (position, _) in mixed.match_indices(".p2align") {
            assert_eq!(index.straddles(position), short_reference_straddles(&mixed, position), "at {position}");
        }
    }

    /// A slice that still holds a short branch to a label it does not define is refused when
    /// assembled, so the listing goes back to the analysed split.
    #[test]
    fn a_short_branch_out_of_its_slice_is_refused() {
        let body = ".p2align 2\n_a:\n    cbz x0, Lfar\n    ret\n.p2align 2\n_b:\nLfar:\n    ret\n";
        let cut = body.find(".p2align 2\n_b:").unwrap();
        let plan = ListingPlan {
            body,
            footer_names: Vec::new(),
            starts: vec![0, cut],
            start_sections: vec![Sect::Text, Sect::Text],
        };
        assert!(assemble_slice(&plan, 0).is_err(), "the short branch cannot leave its slice");
    }
}

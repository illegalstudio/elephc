//! Purpose:
//! Assembles one slice of the user program's AArch64 Mach-O listing into an object file in
//! process, in place of the system `as`.
//!
//! Called from:
//! - `crate::linker::assemble_parallel` for every slice, unless `ELEPHC_ASM=system`.
//!
//! Key details:
//! - The listing the compiler writes uses a small, fixed subset of the assembler language: two
//!   sections (the default text section and `.data`), `.globl`/`.private_extern`, `.p2align`/
//!   `.align`, `.quad`/`.long`/`.byte`/`.ascii`/`.inst`, `.comm`, symbolic labels, `L`-local
//!   labels and numeric `1:` labels referenced as `1f`/`1b`. Anything else is
//!   [`Unsupported`]: the caller assembles the slice with `as`, so a gap costs speed, never
//!   correctness.
//! - Two passes over the text, nothing stored per line: the first places every line (sizes,
//!   alignment, label offsets), the second encodes it.
//! - Like `as`, a branch to a label this object defines is resolved here, page-relative and GOT
//!   accesses always become relocations, and a branch to an undefined symbol becomes
//!   `ARM64_RELOC_BRANCH26`.
//! - The object carries the `LC_BUILD_VERSION` `as` writes on this machine, read once from an
//!   object `as` itself produced, so the linker sees the same platform and versions.

mod encode;

/// The in-tree encoder's bitmask-immediate predicate, shared with codegen unit tests that check
/// the compiler's own predicate against the encoder it must produce loadable text for.
#[cfg(test)]
pub(crate) use encode::logical_immediate;

use crate::fast_hash::FastMap as HashMap;

use object::write::{Object, Relocation, StandardSection, Symbol, SymbolId, SymbolSection};
use object::{
    macho, Architecture, BinaryFormat, Endianness, RelocationFlags, SymbolFlags, SymbolKind,
    SymbolScope,
};

use encode::{encode_instruction, FixupKind};

/// A slice the in-tree assembler does not handle; the message names the first offending line.
#[derive(Debug)]
pub(crate) struct Unsupported(pub(crate) String);

type Result<T> = std::result::Result<T, Unsupported>;

/// The refusal that hands a listing (or slice) to the system assembler, naming what was not modelled.
fn unsupported<T>(what: &str, line: &str) -> Result<T> {
    Err(Unsupported(format!("{what}: {line}")))
}

/// The two sections a generated listing writes into.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Sect {
    Text,
    Data,
    /// `__DATA,__numsite`: the call-site table of the mixed numeric helpers (`.pushsection`).
    NumSite,
}

/// `nop`, the padding `as` inserts when it aligns code.
const NOP: u32 = 0xD503_201F;

#[cfg(test)]
thread_local! {
    /// Instruction texts the second pass parsed rather than took from its cache.
    pub(crate) static INSTRUCTIONS_PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One classified line.
enum Line<'a> {
    Label(&'a str),
    Instruction(&'a str),
    Directive(&'a str, &'a str),
}

/// Classifies one trimmed, non-empty, non-comment line.
///
/// Bytes are tested directly here and in [`lines`]: in a release build without LTO,
/// `strip_suffix(':')` and `starts_with("//")` each called `memcmp`
/// through an outlined `starts_with`, and those calls were the top frames of the assembler.
fn classify(line: &str) -> Line<'_> {
    let bytes = line.as_bytes();
    if bytes.last() == Some(&b':') {
        return Line::Label(&line[..line.len() - 1]);
    }
    if bytes.first() == Some(&b'.') {
        let (name, rest) = match line.bytes().position(|byte| byte.is_ascii_whitespace()) {
            Some(at) => (&line[..at], &line[at + 1..]),
            None => (line, ""),
        };
        return Line::Directive(name, rest.trim_ascii());
    }
    Line::Instruction(line)
}

/// Iterates the trimmed lines worth looking at (blank and comment lines are skipped).
///
/// One `memchr_iter` sweep instead of `str::split`: the split restarted a search per line, and
/// on ~26-byte lines that per-call setup was a third of the assembler's time.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0usize;
    memchr::memchr_iter(b'\n', text.as_bytes())
        .chain(std::iter::once(text.len()))
        .map(move |end| {
            let line = &text[start..end];
            start = end + 1;
            line
        })
        .map(str::trim_ascii)
        .map(strip_trailing_comment)
        .filter(|line| !matches!(line.as_bytes(), [] | [b'/', b'/', ..] | [b';' | b'#', ..]))
}

/// `line` without a trailing `;` or `//` comment.
///
/// The code generator writes explanatory comments after instructions and labels
/// (`str x0, [sp]    ; keep the cleanup base`). A line that starts with `.` is a directive and
/// is returned whole: its string operands may legitimately contain either marker. So is any line
/// with a double quote before the marker, since the marker may then be inside a string.
fn strip_trailing_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    if bytes.first() == Some(&b'.') {
        return line;
    }
    let mut from = 0usize;
    while let Some(found) = memchr::memchr2(b';', b'/', &bytes[from..]) {
        let at = from + found;
        // `#';'` is a character literal, not the start of a comment.
        let quoted = at > 0 && bytes[at - 1] == b'\'' && bytes.get(at + 1) == Some(&b'\'');
        if !quoted && (bytes[at] == b';' || bytes.get(at + 1) == Some(&b'/')) {
            // A double quote before the marker may open a string the marker sits inside
            // (`Lstr: .ascii "a;b"`): cutting there would silently assemble a different
            // object, so the line stays whole and the parser handles or refuses it.
            if memchr::memchr(b'"', &bytes[..at]).is_some() {
                return line;
            }
            return line[..at].trim_ascii_end();
        }
        from = at + 1;
    }
    line
}

/// The lines of a listing given as consecutive parts, each ending at a line boundary.
fn part_lines<'p, 'a: 'p>(parts: &'p [&'a str]) -> impl Iterator<Item = &'a str> + 'p {
    parts.iter().copied().flat_map(lines)
}

/// How the listing's names become the object's: as spelled, or with a split's promoted
/// assembler temporaries renamed.
///
/// A slice of a split listing is assembled straight from the `.s` lines, without rendering a
/// renamed copy of it (see `asm_split::SplitPlan::assembler_parts`): the few temporaries a cut
/// promotes are renamed here, where a name is looked up anyway, instead of in every line.
#[derive(Clone, Copy)]
pub(crate) struct Names<'a> {
    promoted: Option<&'a HashMap<&'a str, String>>,
    local_prefix: &'a str,
}

impl<'a> Names<'a> {
    /// Every name as spelled.
    pub(crate) const IDENTITY: Names<'static> = Names {
        promoted: None,
        local_prefix: "",
    };

    /// Names starting with `local_prefix` renamed through `promoted`.
    pub(crate) fn promoted(promoted: &'a HashMap<&'a str, String>, local_prefix: &'a str) -> Self {
        Self {
            promoted: (!promoted.is_empty()).then_some(promoted),
            local_prefix,
        }
    }

    /// The object's name for the listing's `name`.
    fn get(&self, name: &'a str) -> &'a str {
        match self.promoted {
            // The first byte rules most names out without a `memcmp` call.
            Some(promoted)
                if name.as_bytes().first() == self.local_prefix.as_bytes().first()
                    && name.as_bytes().starts_with(self.local_prefix.as_bytes()) =>
            {
                promoted.get(name).map_or(name, String::as_str)
            }
            _ => name,
        }
    }
}

/// A numeric local label: `1:` defines one, `1f`/`1b` refer to the next or previous definition.
fn numeric_label(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())
}

/// Where a label landed.
#[derive(Clone, Copy, Debug)]
struct Place {
    sect: Sect,
    offset: u64,
}

/// What the first pass learns: every label's place and every symbol attribute.
#[derive(Default)]
struct Layout<'a> {
    labels: HashMap<&'a str, Place>,
    /// The labels not spelled assembler-local (`L…`), as defined: each is a symbol of the object.
    /// Kept beside `labels` so `write_object` need not read the name of every label (a Symfony demo
    /// listing defines 4.4 M `L` labels against 3.3 M others) to find them.
    symbols: Vec<(&'a str, Place)>,
    /// Per numeric label, its definitions in order: (index of the line, place).
    numeric: HashMap<&'a str, Vec<(usize, Place)>>,
    /// `.globl` (false) or `.private_extern` (true) names.
    exported: HashMap<&'a str, bool>,
    /// `.comm name, size, align_log2`.
    commons: Vec<(&'a str, u64, u64)>,
    text_align: u64,
    data_align: u64,
    numsite_align: u64,
    /// Final size of each section, so the second pass allocates it once.
    sizes: [u64; 3],
}

impl<'a> Layout<'a> {
    /// Records a label's place; false when the name was already defined.
    fn define(&mut self, name: &'a str, place: Place) -> bool {
        if self.labels.insert(name, place).is_some() {
            return false;
        }
        if !is_assembler_local(name) {
            self.symbols.push((name, place));
        }
        true
    }
}

/// Whether a label is assembler-local: `as` keeps an `L` label out of the symbol table unless it
/// is exported or a relocation needs a symbol for it.
fn is_assembler_local(name: &str) -> bool {
    name.as_bytes().first() == Some(&b'L')
}

/// Bytes a `.ascii` operand decodes to (`\n`, `\t`, `\\`, `\"`, `\NNN` octal), appended to `out`.
fn decode_ascii(operand: &str, out: &mut Vec<u8>) -> Option<()> {
    let body = operand.strip_prefix('"')?.strip_suffix('"')?;
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        // An unescaped quote inside the operand ends the string: `"a", "b"` is two strings, which
        // this decoder does not model (`as` yields `ab`), so it is refused rather than misread.
        if byte == b'"' {
            return None;
        }
        if byte != b'\\' {
            out.push(byte);
            index += 1;
            continue;
        }
        let escaped = *bytes.get(index + 1)?;
        match escaped {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'\'' => out.push(b'\''),
            b'0'..=b'7' => {
                let mut value = 0u32;
                let mut digits = 0;
                while digits < 3 {
                    match bytes.get(index + 1 + digits) {
                        Some(digit @ b'0'..=b'7') => value = value * 8 + u32::from(digit - b'0'),
                        _ => break,
                    }
                    digits += 1;
                }
                out.push(u8::try_from(value).ok()?);
                index += 1 + digits;
                continue;
            }
            _ => return None,
        }
        index += 2;
    }
    Some(())
}

/// Splits a data directive's operand list at commas (none of its operands contain one).
fn data_operands(rest: &str) -> impl Iterator<Item = &str> {
    rest.split(',').map(str::trim_ascii)
}

/// Parses a plain integer operand: decimal or `0x` hexadecimal, optionally negative.
fn integer(text: &str) -> Option<i64> {
    let (negative, digits) = match text.as_bytes() {
        [b'-', ..] => (true, &text[1..]),
        _ => (false, text),
    };
    let value = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => u64::from_str_radix(&digits[2..], 16).ok()? as i64,
        // A leading zero makes the literal octal, as in `as`: `.byte 010` is 8.
        [b'0', _, ..] => u64::from_str_radix(&digits[1..], 8).ok()? as i64,
        _ => digits.parse::<u64>().ok()? as i64,
    };
    Some(if negative { value.wrapping_neg() } else { value })
}

/// The size in bytes a data directive occupies (`.ascii` is decoded to count it).
#[cfg(test)]
fn data_size(name: &str, rest: &str, scratch: &mut Vec<u8>) -> Option<u64> {
    let width = match name {
        ".quad" | ".xword" => 8,
        ".long" | ".word" | ".inst" | ".4byte" => 4,
        ".short" | ".hword" | ".2byte" => 2,
        ".byte" => 1,
        ".ascii" | ".asciz" => {
            scratch.clear();
            decode_ascii(rest, scratch)?;
            return Some(scratch.len() as u64 + u64::from(name == ".asciz"));
        }
        ".space" | ".zero" | ".skip" => return u64::try_from(integer(rest)?).ok(),
        _ => return None,
    };
    Some(width * data_operands(rest).count() as u64)
}

/// The padding to bring `offset` to a multiple of `1 << log2`.
fn padding(offset: u64, log2: u64) -> u64 {
    let align = 1u64 << log2;
    (align - offset % align) % align
}

/// First pass over one listing: places every line and records labels and symbol attributes.
#[cfg(test)]
fn layout(text: &str) -> Result<Layout<'_>> {
    layout_parts(&[text], Names::IDENTITY)
}

/// [`layout`] over a listing given as consecutive parts, with its names mapped through `names`.
/// The first pass of the two-pass reference (`assemble_parts_two_pass`).
#[cfg(test)]
fn layout_parts<'a>(parts: &[&'a str], names: Names<'a>) -> Result<Layout<'a>> {
    // Sized up front, as `asm_split` does: a slice defines about one label per 400 bytes, and
    // growing a map of hundreds of thousands of labels by doubling rehashes all of it.
    let mut layout = Layout {
        text_align: 2,
        data_align: 0,
        labels: HashMap::with_capacity_and_hasher(
            parts.iter().map(|part| part.len()).sum::<usize>() / 400,
            Default::default(),
        ),
        ..Layout::default()
    };
    let mut sect = Sect::Text;
    let mut saved_sect = Sect::Text;
    let mut offsets = [0u64; 3];
    let mut scratch = Vec::new();
    for (index, line) in part_lines(parts).enumerate() {
        let offset = &mut offsets[sect as usize];
        match classify(line) {
            Line::Label(name) => {
                let place = Place { sect, offset: *offset };
                if numeric_label(name) {
                    layout.numeric.entry(name).or_default().push((index, place));
                } else if !layout.define(names.get(name), place) {
                    return unsupported("label defined twice", line);
                }
            }
            Line::Instruction(_) => {
                if sect != Sect::Text {
                    return unsupported("instruction outside the text section", line);
                }
                *offset += 4;
            }
            Line::Directive(name, rest) => match name {
                ".text" => sect = Sect::Text,
                ".data" => sect = Sect::Data,
                ".pushsection" if rest.starts_with("__DATA,__numsite") => {
                    saved_sect = sect;
                    sect = Sect::NumSite;
                }
                ".popsection" => sect = saved_sect,
                ".globl" | ".global" => {
                    layout.exported.entry(names.get(rest)).or_insert(false);
                }
                ".private_extern" => {
                    layout.exported.insert(names.get(rest), true);
                }
                ".p2align" | ".align" => {
                    let log2 = rest.split(',').next().and_then(integer).and_then(|v| u64::try_from(v).ok());
                    let Some(log2) = log2.filter(|log2| *log2 <= 15) else {
                        return unsupported("alignment", line);
                    };
                    *offset += padding(*offset, log2);
                    let align = match sect {
                        Sect::Text => &mut layout.text_align,
                        Sect::Data => &mut layout.data_align,
                        Sect::NumSite => &mut layout.numsite_align,
                    };
                    *align = (*align).max(log2);
                }
                ".comm" => {
                    let mut parts = data_operands(rest);
                    let (Some(symbol), Some(size)) = (parts.next(), parts.next().and_then(integer)) else {
                        return unsupported("common symbol", line);
                    };
                    let align = parts.next().and_then(integer).unwrap_or(0);
                    layout.commons.push((names.get(symbol), size as u64, align as u64));
                }
                ".subsections_via_symbols" => return unsupported("subsections_via_symbols (its branches need relocations)", line),
                _ => match data_size(name, rest, &mut scratch) {
                    Some(size) => *offset += size,
                    None => return unsupported("directive", line),
                },
            },
        }
    }
    layout.sizes = offsets;
    Ok(layout)
}

/// A relocation the second pass records, applied once every symbol exists.
struct PendingReloc<'a> {
    sect: Sect,
    offset: u64,
    target: &'a str,
    addend: i64,
    r_type: u8,
    r_pcrel: bool,
    r_length: u8,
}

/// Resolves a numeric reference (`1f`, `1b`) made on line `index`.
fn numeric_target(layout: &Layout<'_>, reference: &str, index: usize) -> Option<Place> {
    let (digits, direction) = reference.split_at(reference.len().checked_sub(1)?);
    if !numeric_label(digits) {
        return None;
    }
    let definitions = layout.numeric.get(digits)?;
    // Definitions are in line order, so the nearest one on either side is a binary search away:
    // a Symfony slice defines `1:` over a hundred thousand times.
    let after = definitions.partition_point(|(at, _)| *at <= index);
    match direction {
        "f" => definitions.get(after).map(|(_, place)| *place),
        "b" => {
            let before = definitions.partition_point(|(at, _)| *at < index);
            before.checked_sub(1).and_then(|at| definitions.get(at)).map(|(_, place)| *place)
        }
        _ => None,
    }
}

/// Patches a PC-relative field of `word` for a target `distance` bytes away, or `None` when the
/// distance does not fit.
fn patch_branch(word: u32, kind: FixupKind, distance: i64) -> Option<u32> {
    let fits = |bits: u32, value: i64| value >= -(1 << (bits - 1)) && value < (1 << (bits - 1));
    match kind {
        FixupKind::Branch26 => {
            let words = distance / 4;
            (distance % 4 == 0 && fits(26, words)).then(|| word | (words as u32 & 0x03FF_FFFF))
        }
        FixupKind::Branch19 => {
            let words = distance / 4;
            (distance % 4 == 0 && fits(19, words)).then(|| word | ((words as u32 & 0x7_FFFF) << 5))
        }
        FixupKind::Branch14 => {
            let words = distance / 4;
            (distance % 4 == 0 && fits(14, words)).then(|| word | ((words as u32 & 0x3FFF) << 5))
        }
        FixupKind::Adr21 => fits(21, distance).then(|| {
            let value = distance as u32;
            word | (value & 0x3) << 29 | ((value >> 2) & 0x7_FFFF) << 5
        }),
        _ => None,
    }
}

/// The value of `A - B` for two labels this object defines in one section.
fn label_difference<'a>(layout: &Layout<'a>, operand: &'a str, names: Names<'a>) -> Option<i64> {
    // The first ` - `, found by its `-` alone: `split_once(" - ")` built a substring searcher for
    // every `.quad` operand.
    let bytes = operand.as_bytes();
    let at = memchr::memchr_iter(b'-', bytes)
        .find(|&at| at > 0 && bytes[at - 1] == b' ' && bytes.get(at + 1) == Some(&b' '))?;
    let (left, right) = (&operand[..at - 1], &operand[at + 2..]);
    let (left, right) = (
        layout.labels.get(names.get(left.trim_ascii()))?,
        layout.labels.get(names.get(right.trim_ascii()))?,
    );
    (left.sect == right.sect).then(|| left.offset as i64 - right.offset as i64)
}

/// Splits `sym+8` / `sym-8` into the symbol and its addend.
fn symbol_and_addend(operand: &str) -> (&str, i64) {
    if let Some(at) = operand.rfind(['+', '-']).filter(|at| *at > 0) {
        if let Some(addend) = integer(operand[at..].trim_start_matches('+')) {
            return (operand[..at].trim_ascii(), addend);
        }
    }
    (operand, 0)
}

/// Whether `text` is a plausible symbol or label name.
fn is_symbol(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, b'_' | b'.' | b'$'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$'))
}

/// Assembles one slice into a Mach-O arm64 object.
pub(crate) fn assemble(text: &str) -> Result<Vec<u8>> {
    assemble_parts(&[text], Names::IDENTITY)
}

/// Assembles a listing given as consecutive parts, each ending at a line boundary, with its
/// names mapped through `names`: the object [`assemble`] would build from the parts joined and
/// renamed, without a copy of them.
pub(crate) fn assemble_parts<'a>(parts: &[&'a str], names: Names<'a>) -> Result<Vec<u8>> {
    let assembled = assemble_one_pass(parts, names)?;
    write_object(&assembled.layout, assembled.sections, assembled.relocs)
}

/// One assembled slice before it is written: its labels and attributes, its section bytes, the
/// relocations it needs, and the section it ended in.
struct Assembled<'a> {
    layout: Layout<'a>,
    sections: [Vec<u8>; 3],
    relocs: Vec<PendingReloc<'a>>,
    final_sect: Sect,
}

/// A branch to a label the single pass had not reached yet; resolved once every label is placed.
struct DeferredBranch<'a> {
    /// Line index of the branch, for numeric targets and to keep relocations in line order.
    index: usize,
    offset: u64,
    word: u32,
    kind: FixupKind,
    target: &'a str,
    addend: i64,
    line: &'a str,
}

/// A `.quad`/`.long` operand of the form `A - B`, folded once both labels are placed.
struct DeferredDifference<'a> {
    index: usize,
    /// Operand position on its line, to keep relocations in line order.
    position: usize,
    sect: Sect,
    offset: u64,
    width: usize,
    operand: &'a str,
    line: &'a str,
}

/// Assembles `parts` in ONE pass over their lines, placing labels as it emits bytes.
///
/// The two-pass form read every line twice, once to place labels and size sections and once to
/// encode: on the Symfony demo that is 107 M lines and about a third of the assembler's time. A
/// reference that needs a label's place -- a branch to a later label, `1f`, an `A - B` data
/// operand -- is noted and resolved after the pass; everything else needs no layout. The result
/// is byte for byte the two-pass one (`one_pass_matches_two_pass`), relocations included and in
/// the same order.
fn assemble_one_pass<'a>(parts: &[&'a str], names: Names<'a>) -> Result<Assembled<'a>> {
    let source_len: usize = parts.iter().map(|part| part.len()).sum();
    let mut layout = Layout {
        text_align: 2,
        data_align: 0,
        // About one label per 400 bytes of text, as `asm_split` measured.
        labels: HashMap::with_capacity_and_hasher(source_len / 400, Default::default()),
        ..Layout::default()
    };
    // Code runs about seven source bytes per code byte; reserving that avoids copying a 100 MB
    // section on every doubling.
    let mut sections: [Vec<u8>; 3] = [Vec::with_capacity(source_len / 6), Vec::new(), Vec::new()];
    // (line index, operand position, relocation): sorted back into line order at the end.
    let mut relocs: Vec<(usize, usize, PendingReloc<'a>)> = Vec::new();
    let mut branches: Vec<DeferredBranch<'a>> = Vec::new();
    let mut differences: Vec<DeferredDifference<'a>> = Vec::new();
    let mut sect = Sect::Text;
    let mut saved_sect = Sect::Text;
    let mut plain_words: HashMap<&str, u32> = HashMap::default();
    for (index, line) in part_lines(parts).enumerate() {
        let bytes = &mut sections[sect as usize];
        match classify(line) {
            Line::Label(name) => {
                let place = Place { sect, offset: bytes.len() as u64 };
                if numeric_label(name) {
                    layout.numeric.entry(name).or_default().push((index, place));
                } else if !layout.define(names.get(name), place) {
                    return unsupported("label defined twice", line);
                }
            }
            Line::Instruction(instruction) => {
                if sect != Sect::Text {
                    return unsupported("instruction outside the text section", line);
                }
                if let Some(word) = plain_words.get(instruction) {
                    bytes.extend_from_slice(&word.to_le_bytes());
                    continue;
                }
                #[cfg(test)]
                INSTRUCTIONS_PARSED.with(|count| count.set(count.get() + 1));
                let Some(encoded) = encode_instruction(instruction) else {
                    return unsupported("instruction", line);
                };
                let offset = bytes.len() as u64;
                let word = encoded.word;
                let Some(fixup) = encoded.fixup else {
                    plain_words.insert(instruction, word);
                    bytes.extend_from_slice(&word.to_le_bytes());
                    continue;
                };
                let numeric = numeric_label(fixup.target.trim_end_matches(['f', 'b']));
                let r_type = match fixup.kind {
                    FixupKind::Page21 => Some((macho::ARM64_RELOC_PAGE21, true)),
                    FixupKind::GotPage21 => Some((macho::ARM64_RELOC_GOT_LOAD_PAGE21, true)),
                    FixupKind::PageOff12 => Some((macho::ARM64_RELOC_PAGEOFF12, false)),
                    FixupKind::GotPageOff12 => Some((macho::ARM64_RELOC_GOT_LOAD_PAGEOFF12, false)),
                    FixupKind::Branch26 | FixupKind::Branch19 | FixupKind::Branch14 | FixupKind::Adr21 => None,
                };
                let Some((r_type, r_pcrel)) = r_type else {
                    // A branch: patched now when its target is already placed, else noted.
                    let placed = if numeric {
                        if fixup.target.ends_with('b') {
                            Some(numeric_target(&layout, fixup.target, index).ok_or_else(|| {
                                Unsupported(format!("numeric label: {line}"))
                            })?)
                        } else {
                            None
                        }
                    } else {
                        layout.labels.get(names.get(fixup.target)).copied()
                    };
                    match placed {
                        Some(place) if place.sect == Sect::Text => {
                            let distance = place.offset as i64 + fixup.addend - offset as i64;
                            let word = patch_branch(word, fixup.kind, distance)
                                .ok_or_else(|| Unsupported(format!("branch out of range: {line}")))?;
                            bytes.extend_from_slice(&word.to_le_bytes());
                        }
                        Some(_) => return unsupported("branch into data", line),
                        None => {
                            branches.push(DeferredBranch {
                                index,
                                offset,
                                word,
                                kind: fixup.kind,
                                target: fixup.target,
                                addend: fixup.addend,
                                line,
                            });
                            bytes.extend_from_slice(&word.to_le_bytes());
                        }
                    }
                    continue;
                };
                if numeric {
                    return unsupported("page relocation to a numeric label", line);
                }
                relocs.push((
                    index,
                    0,
                    PendingReloc {
                        sect,
                        offset,
                        target: names.get(fixup.target),
                        addend: fixup.addend,
                        r_type,
                        r_pcrel,
                        r_length: 2,
                    },
                ));
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            Line::Directive(name, rest) => match name {
                ".text" => sect = Sect::Text,
                ".data" => sect = Sect::Data,
                ".pushsection" if rest.starts_with("__DATA,__numsite") => {
                    saved_sect = sect;
                    sect = Sect::NumSite;
                }
                ".popsection" => sect = saved_sect,
                ".globl" | ".global" => {
                    layout.exported.entry(names.get(rest)).or_insert(false);
                }
                ".private_extern" => {
                    layout.exported.insert(names.get(rest), true);
                }
                ".comm" => {
                    let mut operands = data_operands(rest);
                    let (Some(symbol), Some(size)) = (operands.next(), operands.next().and_then(integer)) else {
                        return unsupported("common symbol", line);
                    };
                    let align = operands.next().and_then(integer).unwrap_or(0);
                    layout.commons.push((names.get(symbol), size as u64, align as u64));
                }
                ".subsections_via_symbols" => return unsupported("subsections_via_symbols (its branches need relocations)", line),
                ".p2align" | ".align" => {
                    let log2 = rest.split(',').next().and_then(integer).and_then(|v| u64::try_from(v).ok());
                    let Some(log2) = log2.filter(|log2| *log2 <= 15) else {
                        return unsupported("alignment", line);
                    };
                    let pad = padding(bytes.len() as u64, log2);
                    if sect == Sect::Text && pad % 4 == 0 {
                        for _ in 0..pad / 4 {
                            bytes.extend_from_slice(&NOP.to_le_bytes());
                        }
                    } else {
                        bytes.resize(bytes.len() + pad as usize, 0);
                    }
                    let align = match sect {
                        Sect::Text => &mut layout.text_align,
                        Sect::Data => &mut layout.data_align,
                        Sect::NumSite => &mut layout.numsite_align,
                    };
                    *align = (*align).max(log2);
                }
                ".ascii" | ".asciz" => {
                    if decode_ascii(rest, bytes).is_none() {
                        return unsupported("string", line);
                    }
                    if name == ".asciz" {
                        bytes.push(0);
                    }
                }
                ".space" | ".zero" | ".skip" => {
                    let size = integer(rest).and_then(|size| usize::try_from(size).ok());
                    let Some(size) = size else { return unsupported("space", line) };
                    bytes.resize(bytes.len() + size, 0);
                }
                _ => {
                    let width: usize = match name {
                        ".quad" | ".xword" => 8,
                        ".long" | ".word" | ".inst" | ".4byte" => 4,
                        ".short" | ".hword" | ".2byte" => 2,
                        ".byte" => 1,
                        _ => return unsupported("directive", line),
                    };
                    for (position, operand) in data_operands(rest).enumerate() {
                        let offset = bytes.len() as u64;
                        let value = if let Some(value) = integer(operand) {
                            value
                        } else if is_label_difference(operand) {
                            differences.push(DeferredDifference {
                                index,
                                position,
                                sect,
                                offset,
                                width,
                                operand,
                                line,
                            });
                            0
                        } else {
                            relocs.push((index, position, data_reloc(sect, offset, width, operand, names, line)?));
                            0
                        };
                        bytes.extend_from_slice(&value.to_le_bytes()[..width]);
                    }
                }
            },
        }
    }
    for branch in branches {
        let placed = if numeric_label(branch.target.trim_end_matches(['f', 'b'])) {
            Some(numeric_target(&layout, branch.target, branch.index).ok_or_else(|| {
                Unsupported(format!("numeric label: {}", branch.line))
            })?)
        } else {
            layout.labels.get(names.get(branch.target)).copied()
        };
        match placed {
            Some(place) if place.sect == Sect::Text => {
                let distance = place.offset as i64 + branch.addend - branch.offset as i64;
                let word = patch_branch(branch.word, branch.kind, distance)
                    .ok_or_else(|| Unsupported(format!("branch out of range: {}", branch.line)))?;
                let at = branch.offset as usize;
                sections[Sect::Text as usize][at..at + 4].copy_from_slice(&word.to_le_bytes());
            }
            Some(_) => return unsupported("branch into data", branch.line),
            None if branch.kind == FixupKind::Branch26 => relocs.push((
                branch.index,
                0,
                PendingReloc {
                    sect: Sect::Text,
                    offset: branch.offset,
                    target: names.get(branch.target),
                    addend: branch.addend,
                    r_type: macho::ARM64_RELOC_BRANCH26,
                    r_pcrel: true,
                    r_length: 2,
                },
            )),
            None => return unsupported("short branch to an undefined symbol", branch.line),
        }
    }
    for difference in differences {
        let at = difference.offset as usize;
        match label_difference(&layout, difference.operand, names) {
            Some(value) => {
                sections[difference.sect as usize][at..at + difference.width]
                    .copy_from_slice(&value.to_le_bytes()[..difference.width]);
            }
            None => relocs.push((
                difference.index,
                difference.position,
                data_reloc(difference.sect, difference.offset, difference.width, difference.operand, names, difference.line)?,
            )),
        }
    }
    relocs.sort_by_key(|(index, position, _)| (*index, *position));
    layout.sizes = [sections[0].len() as u64, sections[1].len() as u64, sections[2].len() as u64];
    Ok(Assembled {
        layout,
        sections,
        relocs: relocs.into_iter().map(|(_, _, reloc)| reloc).collect(),
        final_sect: sect,
    })
}

/// Whether a data operand is spelled `A - B`, the form `label_difference` folds.
fn is_label_difference(operand: &str) -> bool {
    let bytes = operand.as_bytes();
    memchr::memchr_iter(b'-', bytes).any(|at| at > 0 && bytes[at - 1] == b' ' && bytes.get(at + 1) == Some(&b' '))
}

/// The relocation of a data operand naming a symbol (with an optional addend).
fn data_reloc<'a>(
    sect: Sect,
    offset: u64,
    width: usize,
    operand: &'a str,
    names: Names<'a>,
    line: &str,
) -> Result<PendingReloc<'a>> {
    let (symbol, addend) = symbol_and_addend(operand);
    let symbol = names.get(symbol);
    if width != 8 || !is_symbol(symbol) {
        return unsupported("data operand", line);
    }
    Ok(PendingReloc {
        sect,
        offset,
        target: symbol,
        addend,
        r_type: macho::ARM64_RELOC_UNSIGNED,
        r_pcrel: false,
        r_length: 3,
    })
}

/// The two-pass assembler `assemble_one_pass` replaced, kept as the reference it is tested
/// against.
#[cfg(test)]
pub(crate) fn assemble_parts_two_pass<'a>(parts: &[&'a str], names: Names<'a>) -> Result<Vec<u8>> {
    let layout = layout_parts(parts, names)?;
    // Allocated once at the size the first pass measured: growing a 150 MB text section by
    // doubling copied it again on every step.
    let mut sections: [Vec<u8>; 3] = layout.sizes.map(|size| Vec::with_capacity(size as usize));
    let mut relocs: Vec<PendingReloc<'_>> = Vec::new();
    let mut sect = Sect::Text;
    let mut saved_sect = Sect::Text;
    // Generated code repeats the same instruction text endlessly (`ldr x0, [x29, #-16]`), and
    // parsing one is most of this pass: an instruction with no symbolic operand always encodes
    // to the same word, so each distinct text is parsed once per slice.
    let mut plain_words: HashMap<&str, u32> = HashMap::default();
    for (index, line) in part_lines(parts).enumerate() {
        let bytes = &mut sections[sect as usize];
        match classify(line) {
            Line::Label(_) => {}
            Line::Instruction(instruction) => {
                if let Some(word) = plain_words.get(instruction) {
                    bytes.extend_from_slice(&word.to_le_bytes());
                    continue;
                }
                #[cfg(test)]
                INSTRUCTIONS_PARSED.with(|count| count.set(count.get() + 1));
                let Some(encoded) = encode_instruction(instruction) else {
                    return unsupported("instruction", line);
                };
                let offset = bytes.len() as u64;
                let mut word = encoded.word;
                if let Some(fixup) = encoded.fixup {
                    let local = if numeric_label(fixup.target.trim_end_matches(['f', 'b'])) {
                        Some(numeric_target(&layout, fixup.target, index).ok_or_else(|| {
                            Unsupported(format!("numeric label: {line}"))
                        })?)
                    } else {
                        layout.labels.get(names.get(fixup.target)).copied()
                    };
                    let (r_type, r_pcrel) = match fixup.kind {
                        FixupKind::Page21 => (macho::ARM64_RELOC_PAGE21, true),
                        FixupKind::GotPage21 => (macho::ARM64_RELOC_GOT_LOAD_PAGE21, true),
                        FixupKind::PageOff12 => (macho::ARM64_RELOC_PAGEOFF12, false),
                        FixupKind::GotPageOff12 => (macho::ARM64_RELOC_GOT_LOAD_PAGEOFF12, false),
                        FixupKind::Branch26 | FixupKind::Branch19 | FixupKind::Branch14 | FixupKind::Adr21 => {
                            match local {
                                Some(place) if place.sect == Sect::Text => {
                                    let distance = place.offset as i64 + fixup.addend - offset as i64;
                                    word = patch_branch(word, fixup.kind, distance)
                                        .ok_or_else(|| Unsupported(format!("branch out of range: {line}")))?;
                                    bytes.extend_from_slice(&word.to_le_bytes());
                                    continue;
                                }
                                Some(_) => return unsupported("branch into data", line),
                                None if fixup.kind == FixupKind::Branch26 => {
                                    (macho::ARM64_RELOC_BRANCH26, true)
                                }
                                None => return unsupported("short branch to an undefined symbol", line),
                            }
                        }
                    };
                    if numeric_label(fixup.target.trim_end_matches(['f', 'b'])) {
                        return unsupported("page relocation to a numeric label", line);
                    }
                    relocs.push(PendingReloc {
                        sect,
                        offset,
                        target: names.get(fixup.target),
                        addend: fixup.addend,
                        r_type,
                        r_pcrel,
                        r_length: 2,
                    });
                } else {
                    plain_words.insert(instruction, word);
                }
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            Line::Directive(name, rest) => match name {
                ".text" => sect = Sect::Text,
                ".data" => sect = Sect::Data,
                ".pushsection" if rest.starts_with("__DATA,__numsite") => {
                    saved_sect = sect;
                    sect = Sect::NumSite;
                }
                ".popsection" => sect = saved_sect,
                ".globl" | ".global" | ".private_extern" | ".comm" => {}
                ".p2align" | ".align" => {
                    let log2 = rest.split(',').next().and_then(integer).unwrap_or(0) as u64;
                    let pad = padding(bytes.len() as u64, log2);
                    if sect == Sect::Text && pad % 4 == 0 {
                        for _ in 0..pad / 4 {
                            bytes.extend_from_slice(&NOP.to_le_bytes());
                        }
                    } else {
                        bytes.resize(bytes.len() + pad as usize, 0);
                    }
                }
                ".ascii" | ".asciz" => {
                    if decode_ascii(rest, bytes).is_none() {
                        return unsupported("string", line);
                    }
                    if name == ".asciz" {
                        bytes.push(0);
                    }
                }
                ".space" | ".zero" | ".skip" => {
                    let size = integer(rest).and_then(|size| usize::try_from(size).ok());
                    let Some(size) = size else { return unsupported("space", line) };
                    bytes.resize(bytes.len() + size, 0);
                }
                _ => {
                    let width: usize = match name {
                        ".quad" | ".xword" => 8,
                        ".long" | ".word" | ".inst" | ".4byte" => 4,
                        ".short" | ".hword" | ".2byte" => 2,
                        ".byte" => 1,
                        _ => return unsupported("directive", line),
                    };
                    for operand in data_operands(rest) {
                        let offset = bytes.len() as u64;
                        let value = if let Some(value) = integer(operand) {
                            value
                        } else if let Some(value) = label_difference(&layout, operand, names) {
                            value
                        } else {
                            let (symbol, addend) = symbol_and_addend(operand);
                            let symbol = names.get(symbol);
                            if width != 8 || !is_symbol(symbol) {
                                return unsupported("data operand", line);
                            }
                            relocs.push(PendingReloc {
                                sect,
                                offset,
                                target: symbol,
                                addend,
                                r_type: macho::ARM64_RELOC_UNSIGNED,
                                r_pcrel: false,
                                r_length: 3,
                            });
                            0
                        };
                        bytes.extend_from_slice(&value.to_le_bytes()[..width]);
                    }
                }
            },
        }
    }
    write_object(&layout, sections, relocs)
}

thread_local! {
    /// Name hashes `write_object` performed on this thread: one per relocation not repeating the
    /// previous one's target, two per symbol label, and none for an assembler-local label that is
    /// neither exported nor relocated against (regression tests hold it).
    pub(crate) static WRITE_NAME_HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Adds `count` to the name hashes counted for the regression tests.
fn count_name_hashes(count: usize) {
    WRITE_NAME_HASHES.with(|cell| cell.set(cell.get() + count));
}

/// Builds the Mach-O object from the placed sections, the labels and the relocations.
fn write_object(layout: &Layout<'_>, sections: [Vec<u8>; 3], relocs: Vec<PendingReloc<'_>>) -> Result<Vec<u8>> {
    let mut object = Object::new(BinaryFormat::MachO, Architecture::Aarch64, Endianness::Little);
    // The listing already spells Mach-O names (`_main`); the writer must not prefix them again.
    object.set_mangling(object::write::Mangling::None);
    if let Some(version) = build_version() {
        object.set_macho_build_version(version);
    }
    // Handed over, not appended: `append_section_data` copied each section into the object.
    let [text_bytes, data_bytes, numsite_bytes] = sections;
    let text = object.section_id(StandardSection::Text);
    object.set_section_data(text, text_bytes, 1 << layout.text_align);
    let data = (!data_bytes.is_empty()).then(|| {
        let data = object.section_id(StandardSection::Data);
        object.set_section_data(data, data_bytes, 1 << layout.data_align);
        data
    });
    // The call-site table is a live-support section (`S_ATTR_LIVE_SUPPORT`): the linker keeps its
    // contents only while what they reference is live, as it does for `__eh_frame` records.
    let numsite = (!numsite_bytes.is_empty()).then(|| {
        let id = object.add_section(b"__DATA".to_vec(), b"__numsite".to_vec(), object::SectionKind::Data);
        object.set_section_data(id, numsite_bytes, 8);
        object.section_mut(id).flags = object::SectionFlags::MachO {
            flags: macho::S_REGULAR | macho::S_ATTR_LIVE_SUPPORT,
        };
        id
    });
    let section_of = |sect: Sect| match sect {
        Sect::Text => Some(text),
        Sect::Data => data,
        Sect::NumSite => numsite,
    };

    // Each distinct relocation target gets a slot, found once per relocation here, so neither the
    // label pass nor the relocation loop below hashes a relocation's name again.
    let mut slot_of: HashMap<&str, u32> = HashMap::default();
    let mut slot_names = 0u32;
    let mut reloc_slots: Vec<u32> = Vec::with_capacity(relocs.len());
    let mut hashes = 0usize;
    // An address load is an `adrp` and an `add`/`ldr` relocated against the same name, one after
    // the other (6.2 M such pairs in a Symfony demo listing): the second reuses the first's slot.
    let mut previous: Option<(&str, u32)> = None;
    for reloc in &relocs {
        let slot = match previous {
            Some((name, slot)) if name == reloc.target => slot,
            _ => {
                hashes += 1;
                let slot = *slot_of.entry(reloc.target).or_insert(slot_names);
                if slot == slot_names {
                    slot_names += 1;
                }
                slot
            }
        };
        previous = Some((reloc.target, slot));
        reloc_slots.push(slot);
    }
    let mut slot_symbols: Vec<Option<SymbolId>> = vec![None; slot_names as usize];
    // Defined labels, in a stable order: by section, then offset, then name. An `L` label is
    // assembler-local: `as` keeps it out of the symbol table unless it is exported or a
    // relocation needs a symbol for it. That is most labels, so they are never visited one by one:
    // the others come from `layout.symbols`, and the few `L` labels that are symbols from the
    // exported names and the relocation targets.
    let mut defined: Vec<(&str, Place, Option<bool>, Option<u32>)> = layout
        .symbols
        .iter()
        .map(|&(name, place)| (name, place, layout.exported.get(name).copied(), slot_of.get(name).copied()))
        .collect();
    hashes += 2 * layout.symbols.len();
    for (&name, &exported) in &layout.exported {
        if is_assembler_local(name) {
            hashes += 2;
            if let Some(&place) = layout.labels.get(name) {
                hashes += 1;
                defined.push((name, place, Some(exported), slot_of.get(name).copied()));
            }
        }
    }
    // An `L` label a relocation targets is not a symbol: `as` addresses the place as an offset from
    // the nearest symbol before it in its section (the section's `ltmp` symbol when none precedes).
    let mut atom_targets: Vec<(u32, Place)> = Vec::new();
    for (&name, &slot) in &slot_of {
        if is_assembler_local(name) && !layout.exported.contains_key(name) {
            hashes += 2;
            if let Some(&place) = layout.labels.get(name) {
                atom_targets.push((slot, place));
            }
        }
    }
    count_name_hashes(hashes);
    defined.sort_by(|(left_name, left, ..), (right_name, right, ..)| {
        (left.sect as u8, left.offset, *left_name).cmp(&(right.sect as u8, right.offset, *right_name))
    });
    // `as` lists the exported symbols and the undefined ones sorted by name, and the local ones in
    // the order it first met them; it also starts each section with a local `ltmpN` symbol.
    let (mut exported_symbols, defined): (Vec<_>, Vec<_>) =
        defined.into_iter().partition(|symbol| symbol.2.is_some());
    exported_symbols.sort_by(|left, right| left.0.cmp(right.0));
    let present: Vec<(Sect, object::write::SectionId)> =
        [Sect::Text, Sect::Data, Sect::NumSite]
            .into_iter()
            .filter_map(|sect| section_of(sect).map(|id| (sect, id)))
            .collect();
    let mut section_symbols = 0usize;
    let mut ltmp_ids: [Option<SymbolId>; 3] = [None; 3];
    let mut atoms: [Vec<(u64, SymbolId)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut add_section_symbols_through =
        |object: &mut Object<'_>, sect: Option<Sect>| {
            while let Some(&(candidate, id)) = present.get(section_symbols) {
                if sect.is_some_and(|wanted| (wanted as u8) < (candidate as u8)) {
                    break;
                }
                ltmp_ids[candidate as usize] = Some(object.add_symbol(Symbol {
                    name: format!("ltmp{section_symbols}").into_bytes(),
                    value: 0,
                    size: 0,
                    kind: SymbolKind::Unknown,
                    scope: SymbolScope::Compilation,
                    weak: false,
                    section: SymbolSection::Section(id),
                    flags: SymbolFlags::None,
                }));
                section_symbols += 1;
            }
        };
    for (name, place, exported, slot) in defined.into_iter().chain(exported_symbols) {
        // A local symbol is preceded by the `ltmp` symbols of its section and the ones before;
        // the first exported symbol is preceded by all of them.
        add_section_symbols_through(&mut object, exported.is_none().then_some(place.sect));
        let Some(section) = section_of(place.sect) else {
            return unsupported("label in an empty section", name);
        };
        let scope = match exported {
            Some(false) => SymbolScope::Dynamic,
            Some(true) => SymbolScope::Linkage,
            None => SymbolScope::Compilation,
        };
        // `Unknown`, not `Text`/`Data`: the Mach-O writer never emits the kind, and for those two
        // `add_symbol` also clones the name into a by-name map (SipHash) this writer never reads.
        let id = object.add_symbol(Symbol {
            name: name.as_bytes().to_vec(),
            value: place.offset,
            size: 0,
            kind: SymbolKind::Unknown,
            scope,
            weak: false,
            section: SymbolSection::Section(section),
            flags: SymbolFlags::None,
        });
        atoms[place.sect as usize].push((place.offset, id));
        if let Some(slot) = slot {
            slot_symbols[slot as usize] = Some(id);
        }
    }
    add_section_symbols_through(&mut object, None);
    // Each targeted `L` label becomes an offset from the nearest symbol at or before it.
    let mut slot_delta = vec![0i64; slot_symbols.len()];
    for atom_list in &mut atoms {
        atom_list.sort_by_key(|(offset, _)| *offset);
    }
    for (slot, place) in atom_targets {
        let list = &atoms[place.sect as usize];
        let (base, id) = match list.partition_point(|(offset, _)| *offset <= place.offset).checked_sub(1) {
            Some(at) => list[at],
            None => match ltmp_ids[place.sect as usize] {
                Some(id) => (0, id),
                None => return unsupported("relocation in an empty section", "L label"),
            },
        };
        slot_symbols[slot as usize] = Some(id);
        slot_delta[slot as usize] = (place.offset - base) as i64;
    }
    // The undefined symbols, sorted by name as `as` lists them: the relocation targets nothing in
    // this object defines, and the common symbols, which `as` writes as undefined externals whose
    // value is the size and whose description holds the alignment (`log2 << 8`). The object
    // crate's own common support would add a zero-fill section and define them there instead.
    let mut undefined: Vec<(&str, u64, u16, SymbolScope, Option<u32>)> = Vec::new();
    let mut common_slot = vec![false; slot_symbols.len()];
    for (name, size, align_log2) in &layout.commons {
        let scope = match layout.exported.get(name) {
            Some(true) => SymbolScope::Linkage,
            _ => SymbolScope::Dynamic,
        };
        let slot = slot_of.get(name).copied();
        if let Some(slot) = slot {
            common_slot[slot as usize] = true;
        }
        undefined.push((name, *size, (*align_log2 as u16) << 8, scope, slot));
    }
    count_name_hashes(2 * layout.commons.len());
    for (&name, &slot) in &slot_of {
        if slot_symbols[slot as usize].is_none() && !common_slot[slot as usize] {
            if !is_symbol(name) {
                return unsupported("relocation target", name);
            }
            undefined.push((name, 0, 0, SymbolScope::Dynamic, Some(slot)));
        }
    }
    undefined.sort_by(|left, right| left.0.cmp(right.0));
    for (name, value, description, scope, slot) in undefined {
        let id = object.add_symbol(Symbol {
            name: name.as_bytes().to_vec(),
            value,
            size: 0,
            kind: SymbolKind::Unknown,
            scope,
            weak: false,
            section: SymbolSection::Undefined,
            flags: SymbolFlags::MachO { n_desc: description },
        });
        if let Some(slot) = slot {
            slot_symbols[slot as usize] = Some(id);
        }
    }
    for (reloc, slot) in relocs.into_iter().zip(reloc_slots) {
        let Some(symbol) = slot_symbols[slot as usize] else {
            return unsupported("relocation target", reloc.target);
        };
        let Some(section) = section_of(reloc.sect) else {
            return unsupported("relocation in an empty section", reloc.target);
        };
        object
            .add_relocation(
                section,
                Relocation {
                    offset: reloc.offset,
                    symbol,
                    addend: reloc.addend + slot_delta[slot as usize],
                    flags: RelocationFlags::MachO {
                        r_type: reloc.r_type,
                        r_pcrel: reloc.r_pcrel,
                        r_length: reloc.r_length,
                    },
                },
            )
            .map_err(|error| Unsupported(format!("relocation: {error}")))?;
    }
    object.write().map_err(|error| Unsupported(format!("object: {error}")))
}

/// Starts reading the build version `as` writes, on a thread of its own, so the slice workers
/// that reach `write_object` find it read instead of waiting on the `as` run together.
pub(crate) fn prefetch_build_version() {
    std::thread::spawn(|| {
        let _ = build_version();
    });
}

/// The `LC_BUILD_VERSION` the system assembler writes on this machine, read once from an object
/// it produced for an empty source.
fn build_version() -> Option<object::write::MachOBuildVersion> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32, u32)>> = std::sync::OnceLock::new();
    let (platform, minos, sdk) = (*VERSION.get_or_init(read_assembler_build_version))?;
    // The struct is `#[non_exhaustive]`, so it is built from its default.
    let mut version = object::write::MachOBuildVersion::default();
    version.platform = platform;
    version.minos = minos;
    version.sdk = sdk;
    Some(version)
}

/// Assembles an empty source with `as -arch arm64` and reads its `LC_BUILD_VERSION`.
///
/// The work happens in a private directory (unpredictable name, created exclusively, mode
/// `0700`). `None` (any failure) makes `build_version()` report no version, and the object is
/// then written without an `LC_BUILD_VERSION`, exactly as for a failed `as`.
fn read_assembler_build_version() -> Option<(u32, u32, u32)> {
    read_build_version_in(&|| crate::linker::archive_dedup::create_private_dir("elephc-inhouse-version-"))
}

/// Runs the version probe inside the directory `make_dir` creates; the directory is removed
/// afterwards. The source file is created with `create_new`, so a planted file or symlink at
/// its path fails the probe instead of being followed and truncated.
fn read_build_version_in(make_dir: &dyn Fn() -> Option<std::path::PathBuf>) -> Option<(u32, u32, u32)> {
    use std::os::unix::fs::OpenOptionsExt;

    let dir = make_dir()?;
    let source = dir.join("empty.s");
    let output = dir.join("empty.o");
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&source)
        .is_ok();
    let bytes = if created {
        let status = std::process::Command::new("as")
            .args(["-arch", "arm64", "-o"])
            .arg(&output)
            .arg(&source)
            .status();
        match status {
            Ok(status) if status.success() => std::fs::read(&output).ok(),
            _ => None,
        }
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = bytes?;
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let ncmds = word(16)? as usize;
    let mut at = 32usize;
    for _ in 0..ncmds {
        let (cmd, size) = (word(at)?, word(at + 4)? as usize);
        if cmd == macho::LC_BUILD_VERSION {
            return Some((word(at + 8)?, word(at + 12)?, word(at + 16)?));
        }
        at += size;
    }
    None
}

#[cfg(test)]
mod tests;

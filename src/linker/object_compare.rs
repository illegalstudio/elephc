//! Purpose:
//! Compares two 64-bit Mach-O relocatable objects the way `ELEPHC_ASM_VERIFY` needs: exactly
//! first, and when the bytes differ, after a documented normalization that ignores only what
//! cannot change what the linker produces.
//!
//! Called from:
//! - `crate::linker::in_tree` when it cross-checks the in-tree assembler against `as`.
//!
//! Key details:
//! - Exact equality is always tried first and reported as [`Comparison::Identical`].
//! - The normalization ([`Comparison::Equivalent`]) ignores exactly what Apple's `as` and the
//!   in-tree writer choose differently without changing the program:
//!   1. the `ltmpN` section-start symbols `as` adds and the writer does not;
//!   2. the order of the symbol table (and with it the string table and the symbol numbers
//!      inside relocations): symbols are compared as a set of
//!      `(name, type, section, description, value)`;
//!   3. a non-exported `L` assembler-local label kept as a local symbol on one side where the
//!      other addresses the same place as an offset from a neighbouring symbol: every
//!      relocation is resolved to
//!      `(kind, target, addend)`, where a target defined in this object is the place
//!      (section, offset) it names and an undefined one is its name, so a relocation against
//!      `Lfoo` and one against `ltmp1 + offset` are the same relocation.
//!   Everything else (header, load commands, section headers, section contents outside the
//!   fields a relocation fills, `LC_BUILD_VERSION`) must be byte-equal.
//! - `LC_DYSYMTAB` is parsed and checked, never skipped:
//!   1. each object on its own: the ranges `[ilocalsym, +nlocalsym)`, `[iextdefsym, +nextdefsym)`
//!      and `[iundefsym, +nundefsym)` must start at 0, be contiguous in that order and cover the
//!      whole raw symbol table, and every symbol must have the kind of its range: no `N_EXT` for a
//!      local, `N_EXT` and a defined type for an exported symbol (`N_PEXT` ones included, as `as`
//!      places them), `N_EXT` and `N_UNDF` for an undefined one (`as` classifies `.comm` symbols
//!      there, as undefined externals carrying their size). The toc, module, external-reference,
//!      indirect-symbol and relocation tables must be empty, as in every object `as` writes for
//!      the compiler's listings; a non-empty one is refused, not skipped;
//!   2. between the objects: `nextdefsym`, `nundefsym` and every remaining field must be equal.
//!      `nlocalsym` (and `iextdefsym`/`iundefsym`, which it shifts) may differ only by the
//!      `ltmpN` and `L` locals of step 2 above, counted with the same predicate that filters them.
//!   The order of symbols inside a range is not compared (`as` sorts the exported and undefined
//!   ranges by name; nothing in `ld` relies on it for relocatable objects).
//! - Anything else is [`Comparison::Different`], with the first difference described; a symbol
//!   difference is named before a `LC_DYSYMTAB` field difference, which is named only when the
//!   symbol sets are equal.
//! - The parser reads only what the compiler's own objects use: one `LC_SEGMENT_64`, `LC_SYMTAB`,
//!   `LC_DYSYMTAB` and `LC_BUILD_VERSION`, no scattered relocations. Anything it cannot read makes
//!   the objects `Different`, never `Equivalent`.

use std::collections::BTreeMap;

/// The result of comparing two objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Comparison {
    /// The bytes are equal.
    Identical,
    /// The bytes differ only by what the module documentation lists.
    Equivalent,
    /// The objects differ in something that matters; the message names the first difference.
    Different(String),
}

/// A relocation resolved for comparison: address, `r_type`, pc-relative, length, target, addend.
type Resolved = (i32, u8, bool, u8, String, i64);

/// One section of an object, canonicalized.
#[derive(Debug, PartialEq, Eq)]
struct Section {
    /// The section header without its file offsets.
    header: Vec<u8>,
    /// The section's contents, with the fields an unsigned relocation fills zeroed.
    data: Vec<u8>,
    /// The section's relocations, resolved and sorted.
    relocations: Vec<Resolved>,
}

/// One symbol: name, `n_type`, `n_sect`, `n_desc`, `n_value`.
type SymbolRecord = (String, u8, u8, u16, u64);

/// An object reduced to what survives the normalization.
#[derive(Debug, PartialEq, Eq)]
struct Canonical {
    /// The 32-byte header with its size-of-commands field cleared.
    header: Vec<u8>,
    /// The load commands other than the segment and the symbol tables, as raw bytes.
    other_commands: Vec<Vec<u8>>,
    /// The segment command's fields except its file offsets.
    segment: Vec<u8>,
    /// The sections in order.
    sections: Vec<Section>,
    /// The symbols that survive the normalization, sorted.
    symbols: Vec<SymbolRecord>,
    /// The `LC_DYSYMTAB` fields with the local range shrunk by the dropped symbols, or `None`
    /// when the object has no such command.
    dysymtab: Option<Vec<u32>>,
    /// Why this object's `LC_DYSYMTAB` partition is invalid against its own symbol table.
    partition_error: Option<String>,
}

/// Reads a little-endian `u32` at `at`.
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Reads a little-endian `u64` at `at`.
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// Reads the NUL-terminated string at `at` in `strtab`.
fn string_at(strtab: &[u8], at: usize) -> Option<String> {
    let tail = strtab.get(at..)?;
    let end = tail.iter().position(|&b| b == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// A section as read from its header: stable header bytes, contents, relocation offset and count.
type RawSection = (Vec<u8>, Vec<u8>, u32, u32);

/// Resolves the relocations of one section (see the module documentation), zeroing the data
/// fields that unsigned relocations fill so that only the resolved value is compared.
fn resolve_relocations(
    bytes: &[u8],
    data: &mut [u8],
    reloff: u32,
    nreloc: u32,
    table: &[SymbolRecord],
    section_addresses: &[u64],
) -> Option<Vec<Resolved>> {
    let mut raw = Vec::new();
    for index in 0..nreloc as usize {
        let at = reloff as usize + index * 8;
        raw.push((u32_at(bytes, at)? as i32, u32_at(bytes, at + 4)?));
    }
    // `ARM64_RELOC_ADDEND` (type 10) carries the addend of the relocation at the same address.
    let mut explicit_addend: BTreeMap<i32, i64> = BTreeMap::new();
    for &(address, word) in &raw {
        if word >> 28 == 10 {
            let value = (word & 0x00ff_ffff) as i64;
            explicit_addend.insert(address, (value << 40) >> 40);
        }
    }
    let mut relocations = Vec::new();
    for (address, word) in raw {
        let r_type = (word >> 28) as u8;
        if r_type == 10 {
            continue;
        }
        let length = ((word >> 25) & 3) as u8;
        let pcrel = (word >> 24) & 1 == 1;
        let is_extern = (word >> 27) & 1 == 1;
        let number = (word & 0x00ff_ffff) as usize;
        let mut addend = explicit_addend.get(&address).copied().unwrap_or(0);
        // An unsigned data relocation keeps its addend in the field it relocates.
        if r_type == 0 {
            let width = 1usize << length;
            let field = data.get_mut(address as usize..address as usize + width)?;
            let mut value = [0u8; 8];
            value[..width].copy_from_slice(field);
            addend += i64::from_le_bytes(value);
            field.fill(0);
        }
        let target = if is_extern {
            let symbol = table.get(number)?;
            if symbol.2 != 0 {
                // Defined here: the place it names, not the label that names it.
                let base = *section_addresses.get(symbol.2 as usize - 1)?;
                addend += symbol.4 as i64 - base as i64;
                format!("section#{}", symbol.2)
            } else {
                symbol.0.clone()
            }
        } else {
            // A section-relative relocation: the field held an address.
            let base = *section_addresses.get(number.checked_sub(1)?)?;
            if r_type == 0 {
                addend -= base as i64;
            }
            format!("section#{number}")
        };
        relocations.push((address, r_type, pcrel, length, target, addend));
    }
    relocations.sort();
    Some(relocations)
}

/// Parses `bytes` into its canonical form, or `None` when it is not an object this reader
/// understands.
fn canonicalize(bytes: &[u8]) -> Option<Canonical> {
    if u32_at(bytes, 0)? != 0xfeed_facf {
        return None;
    }
    let ncmds = u32_at(bytes, 16)? as usize;
    let mut header = bytes.get(..32)?.to_vec();
    header[20..24].fill(0);
    let mut at = 32usize;
    let mut other_commands = Vec::new();
    let mut segment = Vec::new();
    let mut raw_sections: Vec<RawSection> = Vec::new();
    let mut symtab = None;
    let mut dysymtab: Option<[u32; 18]> = None;
    for _ in 0..ncmds {
        let (cmd, size) = (u32_at(bytes, at)?, u32_at(bytes, at + 4)? as usize);
        let body = bytes.get(at..at + size)?;
        match cmd {
            0x19 => {
                // LC_SEGMENT_64: keep name, vm address/size and protections; drop file offset/size.
                segment.extend_from_slice(&body[..8 + 16 + 16]);
                segment.extend_from_slice(&body[56..72]);
                let nsects = u32_at(body, 64)? as usize;
                for index in 0..nsects {
                    let section = body.get(72 + index * 80..72 + (index + 1) * 80)?;
                    let size = u64_at(section, 40)? as usize;
                    let offset = u32_at(section, 48)? as usize;
                    let reloff = u32_at(section, 56)?;
                    let nreloc = u32_at(section, 60)?;
                    let mut stable = section.to_vec();
                    stable[48..52].fill(0);
                    stable[56..64].fill(0);
                    let data = bytes.get(offset..offset + size)?.to_vec();
                    raw_sections.push((stable, data, reloff, nreloc));
                }
            }
            0x2 => {
                symtab = Some((
                    u32_at(body, 8)? as usize,
                    u32_at(body, 12)? as usize,
                    u32_at(body, 16)? as usize,
                    u32_at(body, 20)? as usize,
                ))
            }
            0xb => {
                // LC_DYSYMTAB: cmd, cmdsize and 18 `u32` fields; one command per object.
                if dysymtab.is_some() || size != 80 {
                    return None;
                }
                let mut fields = [0u32; 18];
                for (index, field) in fields.iter_mut().enumerate() {
                    *field = u32_at(body, 8 + index * 4)?;
                }
                dysymtab = Some(fields);
            }
            _ => other_commands.push(body.to_vec()),
        }
        at += size;
    }
    let (symoff, nsyms, stroff, strsize) = symtab?;
    let strtab = bytes.get(stroff..stroff + strsize)?;
    let mut table: Vec<SymbolRecord> = Vec::with_capacity(nsyms);
    for index in 0..nsyms {
        let entry = bytes.get(symoff + index * 16..symoff + (index + 1) * 16)?;
        table.push((
            string_at(strtab, u32_at(entry, 0)? as usize)?,
            entry[4],
            entry[5],
            u16::from_le_bytes([entry[6], entry[7]]),
            u64_at(entry, 8)?,
        ));
    }
    let mut symbols: Vec<SymbolRecord> = table
        .iter()
        .filter(|symbol| !is_normalized_away(symbol))
        .cloned()
        .collect();
    symbols.sort();
    let (partition_error, dysymtab) = match dysymtab {
        Some(fields) => match normalize_dysymtab(&fields, &table) {
            Ok(normalized) => (None, Some(normalized)),
            Err(message) => (Some(message), Some(fields.to_vec())),
        },
        None => (None, None),
    };
    let section_addresses: Vec<u64> = raw_sections
        .iter()
        .map(|(header, ..)| u64_at(header, 32))
        .collect::<Option<_>>()?;
    let mut sections = Vec::new();
    for (header, mut data, reloff, nreloc) in raw_sections {
        let relocations =
            resolve_relocations(bytes, &mut data, reloff, nreloc, &table, &section_addresses)?;
        sections.push(Section { header, data, relocations });
    }
    Some(Canonical { header, other_commands, segment, sections, symbols, dysymtab, partition_error })
}

/// `N_EXT`: the symbol is external.
const N_EXT: u8 = 0x01;
/// `N_TYPE` mask of the symbol's type bits, and `N_STAB` mask of the debugging bits.
const N_TYPE: u8 = 0x0e;
const N_STAB: u8 = 0xe0;

/// Reports whether the normalization drops this symbol from the compared set: the `ltmpN`
/// section-start symbols and the non-exported `L` labels. The same predicate adjusts the
/// `LC_DYSYMTAB` local count, so the two cannot drift apart.
fn is_normalized_away(symbol: &SymbolRecord) -> bool {
    symbol.0.starts_with("ltmp") || (symbol.0.starts_with('L') && symbol.1 & N_EXT == 0)
}

/// Checks the `LC_DYSYMTAB` partition of one object against its own raw symbol table and returns
/// its comparable form: the fields with the local range shrunk by the symbols
/// [`is_normalized_away`] drops (the indices it shifts follow).
///
/// The partition must be `[locals][exported defined][undefined]`, contiguous, starting at 0 and
/// covering the whole table, and every symbol must have the kind of its range: no `N_EXT` for a
/// local, `N_EXT` and a defined type for an exported one, `N_EXT` and `N_UNDF` for an undefined
/// one (`.comm` symbols are undefined externals carrying their size, as `as` classifies them).
/// The toc, module table, external-reference, indirect-symbol and relocation tables must be
/// empty, which is what relocatable objects of the compiler contain; this reader does not parse
/// them, so a non-empty one is refused instead of being skipped.
fn normalize_dysymtab(fields: &[u32; 18], table: &[SymbolRecord]) -> std::result::Result<Vec<u32>, String> {
    let [ilocal, nlocal, iextdef, nextdef, iundef, nundef] =
        [fields[0], fields[1], fields[2], fields[3], fields[4], fields[5]].map(|value| value as usize);
    let total = table.len();
    if ilocal != 0 || iextdef != ilocal + nlocal || iundef != iextdef + nextdef || iundef + nundef != total {
        return Err(format!(
            "LC_DYSYMTAB partition is not contiguous over the {total} symbols: locals [{ilocal}, +{nlocal}), \
             exported [{iextdef}, +{nextdef}), undefined [{iundef}, +{nundef})"
        ));
    }
    let ranges: [(&str, usize, usize, fn(u8) -> bool); 3] = [
        ("local", ilocal, nlocal, |n_type| n_type & N_EXT == 0),
        ("exported defined", iextdef, nextdef, |n_type| {
            n_type & N_EXT != 0 && n_type & N_STAB == 0 && n_type & N_TYPE != 0
        }),
        ("undefined", iundef, nundef, |n_type| {
            n_type & N_EXT != 0 && n_type & N_STAB == 0 && n_type & N_TYPE == 0
        }),
    ];
    for (kind, start, count, accepts) in ranges {
        for (index, symbol) in table[start..start + count].iter().enumerate() {
            if !accepts(symbol.1) {
                return Err(format!(
                    "LC_DYSYMTAB {kind} range [{start}, +{count}) holds symbol {} ({:?}) of the wrong kind (n_type {:#04x})",
                    start + index,
                    symbol.0,
                    symbol.1
                ));
            }
        }
    }
    let dropped = table[ilocal..ilocal + nlocal].iter().filter(|symbol| is_normalized_away(symbol)).count();
    if table.iter().filter(|symbol| is_normalized_away(symbol)).count() != dropped {
        return Err("a symbol the normalization drops lies outside the local range of LC_DYSYMTAB".to_string());
    }
    let shift = dropped as u32;
    // Pairs of (file offset, count): tocoff/ntoc, modtaboff/nmodtab, extrefsymoff/nextrefsyms,
    // indirectsymoff/nindirectsyms, extreloff/nextrel, locreloff/nlocrel.
    for (name, pair) in ["toc", "modtab", "extrefsym", "indirectsym", "extrel", "locrel"].iter().zip(fields[6..].chunks(2)) {
        if pair[1] != 0 {
            return Err(format!("LC_DYSYMTAB has {} {name} entries, which this reader does not parse", pair[1]));
        }
    }
    let mut normalized = fields.to_vec();
    normalized[1] -= shift;
    normalized[2] -= shift;
    normalized[4] -= shift;
    Ok(normalized)
}

/// Describes the first difference between two canonical objects.
fn describe(left: &Canonical, right: &Canonical) -> String {
    if left.header != right.header {
        return "Mach-O headers differ".to_string();
    }
    if left.other_commands != right.other_commands {
        return "load commands differ (LC_BUILD_VERSION or another command)".to_string();
    }
    if left.segment != right.segment {
        return "segment commands differ".to_string();
    }
    if left.sections.len() != right.sections.len() {
        return "section counts differ".to_string();
    }
    for (index, (a, b)) in left.sections.iter().zip(&right.sections).enumerate() {
        if a.header != b.header {
            return format!("section {index} header differs");
        }
        if a.data != b.data {
            let at = a.data.iter().zip(&b.data).position(|(x, y)| x != y);
            return format!("section {index} contents differ (first at byte {at:?})");
        }
        if a.relocations != b.relocations {
            let first = a.relocations.iter().zip(&b.relocations).find(|(x, y)| x != y);
            return format!(
                "section {index} relocations differ ({} against {}): {first:?}",
                a.relocations.len(),
                b.relocations.len()
            );
        }
    }
    let ours: BTreeMap<_, _> = left.symbols.iter().map(|s| (&s.0, s)).collect();
    let theirs: BTreeMap<_, _> = right.symbols.iter().map(|s| (&s.0, s)).collect();
    for (name, symbol) in &ours {
        match theirs.get(name) {
            None => return format!("symbol {name} only in the first object"),
            Some(other) if other != symbol => {
                return format!("symbol {name} differs: {symbol:?} against {other:?}")
            }
            _ => {}
        }
    }
    for name in theirs.keys() {
        if !ours.contains_key(name) {
            return format!("symbol {name} only in the second object");
        }
    }
    // Checked after the symbol sets so a missing or different symbol is named first; a
    // `LC_DYSYMTAB`-only difference (equal symbols) is reported by field name.
    if left.dysymtab != right.dysymtab {
        return describe_dysymtab(left.dysymtab.as_deref(), right.dysymtab.as_deref());
    }
    "symbol tables differ".to_string()
}

/// Names the first `LC_DYSYMTAB` field that differs between two comparable forms.
fn describe_dysymtab(left: Option<&[u32]>, right: Option<&[u32]>) -> String {
    const NAMES: [&str; 18] = [
        "ilocalsym", "nlocalsym", "iextdefsym", "nextdefsym", "iundefsym", "nundefsym", "tocoff", "ntoc",
        "modtaboff", "nmodtab", "extrefsymoff", "nextrefsyms", "indirectsymoff", "nindirectsyms",
        "extreloff", "nextrel", "locreloff", "nlocrel",
    ];
    match (left, right) {
        (Some(a), Some(b)) => match a.iter().zip(b).position(|(x, y)| x != y) {
            Some(index) => format!(
                "LC_DYSYMTAB {} differs ({} against {}; local counts and indices compared after dropping the \
                 ltmp/L locals)",
                NAMES[index], a[index], b[index]
            ),
            None => "LC_DYSYMTAB differs".to_string(),
        },
        _ => "LC_DYSYMTAB present in only one object".to_string(),
    }
}

/// Compares `first` (the system assembler's object) with `second` (the in-tree one).
pub fn compare(first: &[u8], second: &[u8]) -> Comparison {
    if first == second {
        return Comparison::Identical;
    }
    match (canonicalize(first), canonicalize(second)) {
        (Some(a), Some(b)) if a.partition_error.is_some() || b.partition_error.is_some() => {
            let message = a
                .partition_error
                .as_deref()
                .map(|error| format!("first object: {error}"))
                .or_else(|| b.partition_error.as_deref().map(|error| format!("second object: {error}")))
                .unwrap_or_default();
            Comparison::Different(message)
        }
        (Some(a), Some(b)) if a == b => Comparison::Equivalent,
        (Some(a), Some(b)) => Comparison::Different(describe(&a, &b)),
        _ => Comparison::Different("an object could not be parsed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal arm64 Mach-O relocatable object (header, an empty segment, `LC_SYMTAB`
    /// and `LC_DYSYMTAB`) around `symbols` (name, `n_type`, `n_sect`) and the `LC_DYSYMTAB`
    /// `fields`, so the partition checks run on any host without `as`.
    fn synthetic_object(symbols: &[(&str, u8, u8)], fields: [u32; 18]) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let mut entries = Vec::new();
        for (name, n_type, n_sect) in symbols {
            entries.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
            entries.extend_from_slice(&[*n_type, *n_sect, 0, 0]);
            entries.extend_from_slice(&0u64.to_le_bytes());
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let commands_size = 72 + 24 + 80;
        let symoff = 32 + commands_size;
        let stroff = symoff + entries.len();
        let mut object = Vec::new();
        for word in [0xfeed_facfu32, 0x0100_000c, 0, 1, 3, commands_size as u32, 0, 0] {
            object.extend_from_slice(&word.to_le_bytes());
        }
        object.extend_from_slice(&0x19u32.to_le_bytes());
        object.extend_from_slice(&72u32.to_le_bytes());
        object.extend_from_slice(&[0u8; 64]);
        object.extend_from_slice(&2u32.to_le_bytes());
        object.extend_from_slice(&24u32.to_le_bytes());
        for word in [symoff as u32, symbols.len() as u32, stroff as u32, strtab.len() as u32] {
            object.extend_from_slice(&word.to_le_bytes());
        }
        object.extend_from_slice(&0xbu32.to_le_bytes());
        object.extend_from_slice(&80u32.to_le_bytes());
        for field in fields {
            object.extend_from_slice(&field.to_le_bytes());
        }
        object.extend_from_slice(&entries);
        object.extend_from_slice(&strtab);
        object
    }

    /// `LC_DYSYMTAB` fields for the three ranges, with every table empty.
    fn partition(local: [u32; 2], extdef: [u32; 2], undef: [u32; 2]) -> [u32; 18] {
        let mut fields = [0u32; 18];
        fields[..6].copy_from_slice(&[local[0], local[1], extdef[0], extdef[1], undef[0], undef[1]]);
        fields
    }

    /// A local, two exported symbols and an undefined one, correctly partitioned.
    const SYMBOLS: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];

    /// The partition matching [`SYMBOLS`].
    fn good() -> [u32; 18] {
        partition([0, 1], [1, 2], [3, 1])
    }

    /// Asserts that comparing the two objects is `Different` and the message contains `needle`.
    fn assert_different(first: &[u8], second: &[u8], needle: &str) {
        match compare(first, second) {
            Comparison::Different(message) => {
                assert!(message.contains(needle), "expected `{needle}` in `{message}`")
            }
            other => panic!("expected a difference mentioning `{needle}`, got {other:?}"),
        }
    }

    /// A correct partition compares equal to itself, and the synthetic builder is parseable.
    #[test]
    fn a_valid_partition_is_accepted() {
        let object = synthetic_object(&SYMBOLS, good());
        assert!(canonicalize(&object).is_some());
        assert_eq!(compare(&object, &object.clone()), Comparison::Identical);
        let again = synthetic_object(&SYMBOLS, good());
        assert_eq!(compare(&object, &again), Comparison::Identical);
    }

    /// An exported symbol counted in the local range makes its object `Different`.
    #[test]
    fn an_exported_symbol_counted_as_local_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let wrong = synthetic_object(&SYMBOLS, partition([0, 2], [2, 1], [3, 1]));
        assert_different(&valid, &wrong, "second object: LC_DYSYMTAB local range [0, +2)");
        assert_different(&wrong, &valid, "first object: LC_DYSYMTAB local range [0, +2)");
    }

    /// An undefined range starting one symbol late is not contiguous and is `Different`.
    #[test]
    fn iundefsym_off_by_one_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let wrong = synthetic_object(&SYMBOLS, partition([0, 1], [1, 2], [4, 1]));
        assert_different(&valid, &wrong, "not contiguous");
    }

    /// Ranges that disagree between the objects, each internally valid, are `Different`.
    #[test]
    fn nextdefsym_differing_between_the_objects_is_different() {
        let symbols: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x01, 0), ("_u", 0x01, 0)];
        let one = synthetic_object(&SYMBOLS, good());
        let other = synthetic_object(&symbols, partition([0, 1], [1, 1], [2, 2]));
        assert_different(&one, &other, "symbol _b differs");
    }

    /// With equal symbol sets, a `LC_DYSYMTAB`-only difference (a table offset with a zero count)
    /// is still reported by its field name.
    #[test]
    fn a_dysymtab_only_difference_is_named_by_field() {
        let one = synthetic_object(&SYMBOLS, good());
        let mut fields = good();
        fields[6] = 0x400;
        let other = synthetic_object(&SYMBOLS, fields);
        assert_different(&one, &other, "LC_DYSYMTAB tocoff differs");
    }

    /// A non-empty indirect symbol table on one side is refused.
    #[test]
    fn a_non_empty_indirect_symbol_table_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let mut fields = good();
        fields[12] = 0x400;
        fields[13] = 2;
        let wrong = synthetic_object(&SYMBOLS, fields);
        assert_different(&valid, &wrong, "indirectsym");
    }

    /// The local range may differ by exactly the `ltmp`/`L` locals the normalization drops, and
    /// by nothing else: one extra `ltmp` local is equivalent, one extra ordinary local is not.
    #[test]
    fn the_local_count_may_differ_only_by_the_dropped_locals() {
        let plain = synthetic_object(&SYMBOLS, good());
        let with_ltmp: [(&str, u8, u8); 5] =
            [("ltmp0", 0x0e, 1), ("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];
        let shifted = synthetic_object(&with_ltmp, partition([0, 2], [2, 2], [4, 1]));
        assert_eq!(compare(&plain, &shifted), Comparison::Equivalent);
        let with_local: [(&str, u8, u8); 5] =
            [("_m", 0x0e, 1), ("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];
        let extra = synthetic_object(&with_local, partition([0, 2], [2, 2], [4, 1]));
        assert_different(&plain, &extra, "symbol _m only in the second object");
    }

    /// A kind mismatch inside a correctly sized range is caught: an undefined external in the
    /// exported range, and a defined symbol in the undefined range.
    #[test]
    fn a_symbol_of_the_wrong_kind_in_a_range_is_different() {
        let swapped: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x01, 0), ("_u", 0x0f, 1)];
        let wrong = synthetic_object(&swapped, good());
        let valid = synthetic_object(&SYMBOLS, good());
        assert_different(&valid, &wrong, "exported defined range [1, +2) holds symbol 2");
        let undefined_defined: [(&str, u8, u8); 4] =
            [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x0f, 1)];
        let wrong = synthetic_object(&undefined_defined, good());
        assert_different(&valid, &wrong, "undefined range [3, +1) holds symbol 3");
    }

    /// A real pair, the in-tree writer's object against `as`'s for one listing with locals, a
    /// private-extern, exported and undefined symbols and a `.comm`, passes the partition checks
    /// on both sides and compares as not `Different`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_real_in_tree_and_system_pair_passes_the_partition_checks() {
        let listing = ".text\n.globl _main\n.p2align 2\n_main:\n    bl _helper\n    adrp x0, _counter@PAGE\n    \
add x0, x0, _counter@PAGEOFF\n    bl _undefined_b\n    bl _undefined_a\n    ret\n_helper:\n    ret\n.globl _zed\n_zed:\n    ret\n\
.private_extern _priv\n_priv:\n    ret\n.globl _alpha\n_alpha:\n    ret\nLloc:\n    ret\n.data\n.p2align 3\n_table:\n    \
.quad _helper\n    .quad _undefined_a\n    .quad Lloc\n.comm _counter, 8, 3\n";
        let system = system_object(listing, "pair_system").unwrap();
        let ours = crate::linker::inhouse::assemble(listing).expect("the in-tree assembler handles the listing");
        for (name, object) in [("system", &system), ("in-tree", &ours)] {
            let canonical = canonicalize(object).unwrap_or_else(|| panic!("{name} object parses"));
            assert_eq!(canonical.partition_error, None, "{name} partition");
            assert!(canonical.dysymtab.is_some(), "{name} has an LC_DYSYMTAB");
        }
        assert!(
            matches!(compare(&system, &ours), Comparison::Identical | Comparison::Equivalent),
            "{:?}",
            compare(&system, &ours)
        );
    }

    /// Identical bytes are `Identical`, and garbage never compares `Equivalent`.
    #[test]
    fn identical_and_unparsable_inputs() {
        assert_eq!(compare(b"abc", b"abc"), Comparison::Identical);
        assert!(matches!(compare(b"abc", b"abd"), Comparison::Different(_)));
    }

    /// Assembles `listing` with the system assembler and returns its object, or `None` when
    /// `as` is unavailable or refuses it.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn system_object(listing: &str, name: &str) -> Option<Vec<u8>> {
        let dir = crate::linker::archive_dedup::create_private_dir(&format!("elephc_cmp_{name}_"))?;
        let (source, object) = (dir.join("a.s"), dir.join("a.o"));
        std::fs::write(&source, listing).ok()?;
        let status = std::process::Command::new("as")
            .args(["-arch", "arm64", "-o"])
            .arg(&object)
            .arg(&source)
            .status()
            .ok()?;
        let bytes = status.success().then(|| std::fs::read(&object).ok()).flatten();
        let _ = std::fs::remove_dir_all(&dir);
        bytes
    }

    /// Two listings that differ in one instruction are `Different`, not `Equivalent`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_changed_instruction_is_a_difference() {
        let one = system_object(".globl _f\n_f:\n    mov x0, #1\n    ret\n", "one").unwrap();
        let two = system_object(".globl _f\n_f:\n    mov x0, #2\n    ret\n", "two").unwrap();
        assert!(matches!(compare(&one, &two), Comparison::Different(_)));
    }

    /// The same listing assembled twice is identical and parses.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn the_same_listing_twice_is_identical() {
        let listing = ".globl _a\n.globl _b\n_a:\n    ret\n_b:\n    bl _external\n    ret\n";
        let one = system_object(listing, "ord1").unwrap();
        let again = system_object(listing, "ord2").unwrap();
        assert_eq!(compare(&one, &again), Comparison::Identical);
        assert!(canonicalize(&one).is_some());
    }

    /// A relocation against an `L` label and the same place spelled as an offset from the
    /// section's first symbol resolve to the same relocation, and a different place does not.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_relocation_is_resolved_to_the_place_it_names() {
        let by_label = ".globl _f\n_f:\n    ret\nLhere:\n    ret\n.data\n_d:\n    .quad Lhere\n";
        let by_offset = ".globl _f\n_f:\n    ret\n    ret\n.data\n_d:\n    .quad _f+4\n";
        let elsewhere = ".globl _f\n_f:\n    ret\n    ret\n.data\n_d:\n    .quad _f+8\n";
        let a = canonicalize(&system_object(by_label, "r1").unwrap()).unwrap();
        let b = canonicalize(&system_object(by_offset, "r2").unwrap()).unwrap();
        let c = canonicalize(&system_object(elsewhere, "r3").unwrap()).unwrap();
        assert_eq!(a.sections[1].relocations, b.sections[1].relocations);
        assert_ne!(a.sections[1].relocations, c.sections[1].relocations);
    }
}

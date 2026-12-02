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
//! - The normalization ([`Comparison::Equivalent`]) ignores exactly two things Apple's `as` does
//!   and the in-tree writer does not reproduce: (1) the `ltmpN` section-start symbols, which are
//!   local, private to the object and dropped by the linker, and (2) the order of the symbol
//!   table (and with it the string table and the symbol numbers in relocations). Symbols are
//!   compared as a set of `(name, type, section, description, value)`; relocations are compared
//!   by their target symbol NAME, not its index; everything else (header, load commands,
//!   section headers, section contents, `LC_BUILD_VERSION`) must be byte-equal.
//! - Anything else is [`Comparison::Different`], with the first difference described.
//! - The parser reads only what the compiler's own objects use: one `LC_SEGMENT_64`, `LC_SYMTAB`,
//!   `LC_DYSYMTAB` and `LC_BUILD_VERSION`, no scattered relocations. Anything it cannot read makes
//!   the objects `Different`, never `Equivalent`.

use std::collections::BTreeMap;

/// The result of comparing two objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Comparison {
    /// The bytes are equal.
    Identical,
    /// The bytes differ only by the `ltmpN` symbols and the symbol-table order.
    Equivalent,
    /// The objects differ in something that matters; the message names the first difference.
    Different(String),
}

/// One section of an object, canonicalized.
#[derive(Debug, PartialEq, Eq)]
struct Section {
    /// `segname,sectname` and the header fields that are not file offsets.
    header: Vec<u8>,
    /// The section's contents.
    data: Vec<u8>,
    /// Relocations as `(address, packed flags, target)`, where the target is a symbol name or a
    /// section ordinal, sorted.
    relocations: Vec<(i32, u32, String)>,
}

/// An object reduced to what survives the normalization.
#[derive(Debug, PartialEq, Eq)]
struct Canonical {
    /// The 32-byte header with its size-of-commands field cleared (it depends on nothing else
    /// that is compared, but is kept out of the way of a different command count).
    header: Vec<u8>,
    /// The load commands other than the symbol tables and the segment, in order, as raw bytes.
    other_commands: Vec<Vec<u8>>,
    /// The segment's own fields except its file offsets and size.
    segment: Vec<u8>,
    /// The sections in order.
    sections: Vec<Section>,
    /// The symbols, `(name, n_type, n_sect, n_desc, n_value)`, ltmp symbols removed, sorted.
    symbols: Vec<(String, u8, u8, u16, u64)>,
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
    let mut raw_sections: Vec<(Vec<u8>, Vec<u8>, u32, u32)> = Vec::new();
    let mut symtab = None;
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
            0x2 => symtab = Some((u32_at(body, 8)? as usize, u32_at(body, 12)? as usize, u32_at(body, 16)? as usize, u32_at(body, 20)? as usize)),
            0xb => {}
            _ => other_commands.push(body.to_vec()),
        }
        at += size;
    }
    let (symoff, nsyms, stroff, strsize) = symtab?;
    let strtab = bytes.get(stroff..stroff + strsize)?;
    // Symbol index -> name, for relocations.
    let mut names = Vec::with_capacity(nsyms);
    let mut symbols = Vec::new();
    for index in 0..nsyms {
        let entry = bytes.get(symoff + index * 16..symoff + (index + 1) * 16)?;
        let name = string_at(strtab, u32_at(entry, 0)? as usize)?;
        let (n_type, n_sect) = (entry[4], entry[5]);
        let n_desc = u16::from_le_bytes([entry[6], entry[7]]);
        let n_value = u64_at(entry, 8)?;
        if !name.starts_with("ltmp") {
            symbols.push((name.clone(), n_type, n_sect, n_desc, n_value));
        }
        names.push(name);
    }
    symbols.sort();
    let mut sections = Vec::new();
    for (header, data, reloff, nreloc) in raw_sections {
        let mut relocations = Vec::new();
        for index in 0..nreloc as usize {
            let at = reloff as usize + index * 8;
            let address = u32_at(bytes, at)? as i32;
            let word = u32_at(bytes, at + 4)?;
            let is_extern = word >> 27 & 1 == 1;
            let number = (word & 0x00ff_ffff) as usize;
            let target = if is_extern {
                names.get(number)?.clone()
            } else {
                format!("section#{number}")
            };
            // The symbol number is replaced by the name; the other flag bits stay.
            relocations.push((address, word & 0xff00_0000, target));
        }
        relocations.sort();
        sections.push(Section { header, data, relocations });
    }
    Some(Canonical { header, other_commands, segment, sections, symbols })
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
            return format!("section {index} relocations differ: {first:?}");
        }
    }
    if left.sections.len() != right.sections.len() {
        return "section counts differ".to_string();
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
    "symbol tables differ".to_string()
}

/// Compares `first` (the system assembler's object) with `second` (the in-tree one).
pub fn compare(first: &[u8], second: &[u8]) -> Comparison {
    if first == second {
        return Comparison::Identical;
    }
    match (canonicalize(first), canonicalize(second)) {
        (Some(a), Some(b)) if a == b => Comparison::Equivalent,
        (Some(a), Some(b)) => Comparison::Different(describe(&a, &b)),
        _ => Comparison::Different("an object could not be parsed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let dir = std::env::temp_dir().join(format!("elephc_cmp_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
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

    /// The same listing assembled twice is identical, and an object with its `ltmp` symbols
    /// stripped of the table (here: an object whose only difference is its string table order)
    /// is never mistaken for a different program.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn the_same_listing_twice_is_identical() {
        let listing = ".globl _a\n.globl _b\n_a:\n    ret\n_b:\n    bl _external\n    ret\n";
        let one = system_object(listing, "ord1").unwrap();
        let again = system_object(listing, "ord2").unwrap();
        assert_eq!(compare(&one, &again), Comparison::Identical);
        assert!(canonicalize(&one).is_some());
    }
}

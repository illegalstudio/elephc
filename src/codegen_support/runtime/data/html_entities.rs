//! Purpose:
//! Emits the named HTML entity table consumed by `__rt_html_entity_decode`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::data::fixed::emit_runtime_data_fixed()`.
//!
//! Key details:
//! - One global `_html_entity_data` blob: a `count` word, one 48-byte record per entity
//!   (`name_offset`, `name_len`, `value_offset`, `value_len`, `is_xml_core`, `is_html4`), then the
//!   name and UTF-8 value byte blobs. Offsets are relative to the blob start, so the table needs
//!   no per-entry relocation.
//! - The table is the full HTML5 named-entity set, names include their terminating `;`, and it
//!   is already sorted by name. `is_xml_core` marks the five entities XML 1.0 defines
//!   (`lt;`, `gt;`, `amp;`, `quot;`, `apos;`) and `is_html4` marks the HTML 4.01 names, so
//!   `ENT_XML1`, `ENT_HTML401` and `ENT_XHTML` cannot accept HTML5-only names.
//! - The data is target-independent, so it belongs to the cached fixed runtime section.

use std::fmt::Write as _;

use super::instanceof::escaped_bytes;
use elephc_builtin_contract::html_entities::{
    HTML401_ENTITY_NAMES, HTML5_ENTITY_VALUES as ENTITY_TABLE,
};

/// Record width in bytes: six 64-bit fields.
const RECORD_BYTES: usize = 6 * 8;

/// Appends the `_html_entity_data` blob to the fixed runtime data section.
pub(crate) fn emit_html_entity_data(out: &mut String) {
    let names_bytes: usize = ENTITY_TABLE.iter().map(|(name, _)| name.len()).sum();
    let mut name_offset = 8 + ENTITY_TABLE.len() * RECORD_BYTES;
    let mut value_offset = name_offset + names_bytes;
    let html4: std::collections::HashSet<&str> = HTML401_ENTITY_NAMES
        .iter()
        .map(|name| *name)
        .collect();
    out.push_str(".p2align 3\n.globl _html_entity_data\n_html_entity_data:\n");
    let _ = writeln!(out, "    .quad {}", ENTITY_TABLE.len());
    for (name, value) in ENTITY_TABLE {
        let bare = name.strip_suffix(';').unwrap_or(name);
        let xml_core = u64::from(matches!(name, "lt;" | "gt;" | "amp;" | "quot;" | "apos;"));
        let html4 = u64::from(html4.contains(bare));
        let _ = writeln!(
            out,
            "    .quad {}, {}, {}, {}, {}, {}",
            name_offset,
            name.len(),
            value_offset,
            value.len(),
            xml_core,
            html4
        );
        name_offset += name.len();
        value_offset += value.len();
    }
    for (name, _) in ENTITY_TABLE {
        let _ = writeln!(out, "    .ascii \"{}\"", escaped_bytes(name.as_bytes()));
    }
    for (_, value) in ENTITY_TABLE {
        let _ = writeln!(out, "    .ascii \"{}\"", escaped_bytes(value.as_bytes()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every emitted record points inside its region: names lie in the name blob and values in
    /// the value blob, the two regions do not overlap, and the five XML core entities are
    /// flagged exactly once each.
    #[test]
    fn entity_blob_offsets_stay_inside_the_table() {
        let mut out = String::new();
        emit_html_entity_data(&mut out);
        let names_bytes: usize = ENTITY_TABLE.iter().map(|(name, _)| name.len()).sum();
        let values_bytes: usize = ENTITY_TABLE.iter().map(|(_, value)| value.len()).sum();
        let names_start = 8 + ENTITY_TABLE.len() * RECORD_BYTES;
        let names_end = names_start + names_bytes;
        let blob_end = names_end + values_bytes;
        let records: Vec<Vec<usize>> = out
            .lines()
            .filter(|line| line.starts_with("    .quad "))
            .map(|line| {
                line.trim_start_matches("    .quad ")
                    .split(", ")
                    .map(|field| field.parse().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(records.len(), ENTITY_TABLE.len() + 1);
        assert_eq!(records[0], vec![ENTITY_TABLE.len()]);
        let mut core = 0;
        for (index, record) in records[1..].iter().enumerate() {
            let [name_off, name_len, value_off, value_len, xml_core, _html4] = record.as_slice() else {
                panic!("record {index} has {} fields", record.len());
            };
            let (name, value) = ENTITY_TABLE[index];
            assert_eq!(*name_len, name.len());
            assert_eq!(*value_len, value.len());
            assert!(*name_off >= names_start && name_off + name_len <= names_end);
            assert!(*value_off >= names_end && value_off + value_len <= blob_end);
            core += *xml_core as usize;
        }
        assert_eq!(core, 5);
    }
}

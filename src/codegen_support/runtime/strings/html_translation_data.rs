//! Purpose:
//! The HTML entity tables and single-byte charset maps behind `get_html_translation_table()`,
//! and their encoding as the data tables `__rt_get_html_translation_table` reads.
//!
//! Called from:
//! - `crate::codegen_support::runtime::strings::html_translation_table`, which emits the
//!   runtime helper and hands the encoded tables to the runtime data section.
//!
//! Key details:
//! - The entity tables live in `elephc_builtin_contract::html_entities`, which eval reads too.
//!   An entity is `codepoint[-codepoint]:name`, code points in hex.
//! - The charset maps were generated from PHP 8.5.10.
//! - A charset map lists `byte:codepoint` for the bytes above 0x7F that carry a character;
//!   ASCII maps to itself, except that php-src maps no control character to MacRoman.
//! - An encoded entity is its name length, the first code point in three bytes and the
//!   second in two (zero when there is none), little-endian, then the name. A zero length
//!   ends a table.
//! - An encoded charset map is 256 little-endian 16-bit code points indexed by byte, with
//!   `UNMAPPED` for a byte that has none. php-src resolves a code point to the last byte
//!   that maps to it, which is what the encoding keeps.

pub(super) use elephc_builtin_contract::html_entities::{
    ENTITIES_HTML401, ENTITIES_HTML5, SPECIAL_APOS, SPECIAL_HTML401,
};

/// Charset id of UTF-8, the default and the fallback of an unsupported name.
pub(super) const CHARSET_UTF8: u8 = 0;
/// Charset id shared by the multi-byte charsets, which only carry the special characters.
pub(super) const CHARSET_MULTIBYTE: u8 = 1;
/// Charset id of ISO-8859-1, the first single-byte map.
pub(super) const CHARSET_LATIN1: u8 = 2;
/// Marks a byte without a character in an encoded charset map.
pub(super) const UNMAPPED: u16 = 0xFFFF;
/// Bytes one encoded charset map takes.
pub(super) const CHARSET_MAP_BYTES: usize = 512;
/// Bytes of an encoded entity before its name.
pub(super) const ENTITY_HEADER_BYTES: usize = 6;

/// How a charset places the entities' code points.
pub(super) enum Charset {
    /// Code points are written in UTF-8.
    Utf8,
    /// Only the special characters are listed.
    Multibyte,
    /// Every byte is its own code point.
    Latin1,
    /// ASCII from `first_ascii` up maps to itself; `pairs` lists the upper half.
    Map { first_ascii: u8, pairs: &'static str },
}

/// The supported charset names, lowercase, as php-src's `charset_map` groups them.
pub(super) const CHARSETS: &[(&[&str], Charset)] = &[
    (
        &["utf-8"],
        Charset::Utf8,
    ),
    (
        &["big5", "950", "gb2312", "936", "big5-hkscs", "shift_jis", "sjis", "932", "eucjp", "euc-jp", "eucjp-win"],
        Charset::Multibyte,
    ),
    (
        &["iso-8859-1", "iso8859-1"],
        Charset::Latin1,
    ),
    (
        &["iso-8859-15", "iso8859-15"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            a0:a0,a1:a1,a2:a2,a3:a3,a4:20ac,a5:a5,a6:160,a7:a7,a8:161,a9:a9,aa:aa,ab:ab,ac:ac,ad:ad,\
            ae:ae,af:af,b0:b0,b1:b1,b2:b2,b3:b3,b4:17d,b5:b5,b6:b6,b7:b7,b8:17e,b9:b9,ba:ba,bb:bb,\
            bc:152,bd:153,be:178,bf:bf,c0:c0,c1:c1,c2:c2,c3:c3,c4:c4,c5:c5,c6:c6,c7:c7,c8:c8,c9:c9,\
            ca:ca,cb:cb,cc:cc,cd:cd,ce:ce,cf:cf,d0:d0,d1:d1,d2:d2,d3:d3,d4:d4,d5:d5,d6:d6,d7:d7,d8:d8,\
            d9:d9,da:da,db:db,dc:dc,dd:dd,de:de,df:df,e0:e0,e1:e1,e2:e2,e3:e3,e4:e4,e5:e5,e6:e6,e7:e7,\
            e8:e8,e9:e9,ea:ea,eb:eb,ec:ec,ed:ed,ee:ee,ef:ef,f0:f0,f1:f1,f2:f2,f3:f3,f4:f4,f5:f5,f6:f6,\
            f7:f7,f8:f8,f9:f9,fa:fa,fb:fb,fc:fc,fd:fd,fe:fe,ff:ff",
        },
    ),
    (
        &["cp1252", "windows-1252", "1252"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            80:20ac,82:201a,83:192,84:201e,85:2026,86:2020,87:2021,88:2c6,89:2030,8a:160,8b:2039,8c:152,\
            8e:17d,91:2018,92:2019,93:201c,94:201d,95:2022,96:2013,97:2014,98:2dc,99:2122,9a:161,\
            9b:203a,9c:153,9e:17e,9f:178,a0:a0,a1:a1,a2:a2,a3:a3,a4:a4,a5:a5,a6:a6,a7:a7,a8:a8,a9:a9,\
            aa:aa,ab:ab,ac:ac,ad:ad,ae:ae,af:af,b0:b0,b1:b1,b2:b2,b3:b3,b4:b4,b5:b5,b6:b6,b7:b7,b8:b8,\
            b9:b9,ba:ba,bb:bb,bc:bc,bd:bd,be:be,bf:bf,c0:c0,c1:c1,c2:c2,c3:c3,c4:c4,c5:c5,c6:c6,c7:c7,\
            c8:c8,c9:c9,ca:ca,cb:cb,cc:cc,cd:cd,ce:ce,cf:cf,d0:d0,d1:d1,d2:d2,d3:d3,d4:d4,d5:d5,d6:d6,\
            d7:d7,d8:d8,d9:d9,da:da,db:db,dc:dc,dd:dd,de:de,df:df,e0:e0,e1:e1,e2:e2,e3:e3,e4:e4,e5:e5,\
            e6:e6,e7:e7,e8:e8,e9:e9,ea:ea,eb:eb,ec:ec,ed:ed,ee:ee,ef:ef,f0:f0,f1:f1,f2:f2,f3:f3,f4:f4,\
            f5:f5,f6:f6,f7:f7,f8:f8,f9:f9,fa:fa,fb:fb,fc:fc,fd:fd,fe:fe,ff:ff",
        },
    ),
    (
        &["koi8-r", "koi8-ru", "koi8r"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            80:2500,81:2502,82:250c,83:2510,84:2514,85:2518,86:251c,87:2524,88:252c,89:2534,8a:253c,\
            8b:2580,8c:2584,8d:2588,90:2591,91:2592,92:2593,96:221a,97:2248,98:2264,99:2265,9a:a0,9c:b0,\
            9d:b2,9e:b7,9f:f7,a0:2550,a1:2551,a2:2552,a3:451,a4:2553,a5:2554,a6:2555,a7:2556,a8:2557,\
            a9:2558,aa:2559,ab:255a,ac:255b,ad:255c,ae:255d,af:255e,b0:255f,b1:2560,b2:2561,b3:401,\
            b4:2562,b5:2563,b6:2564,b7:2565,b8:2566,b9:2567,ba:2568,bb:2569,bc:256a,bd:256b,be:256c,\
            bf:a9,c0:44e,c1:430,c2:431,c3:446,c4:434,c5:435,c6:444,c7:433,c8:445,c9:438,ca:439,cb:43a,\
            cc:43b,cd:43c,ce:43d,cf:43e,d0:43f,d1:44f,d2:440,d3:441,d4:442,d5:443,d6:436,d7:432,d8:44c,\
            d9:44b,da:437,db:448,dc:44d,dd:449,de:447,df:44a,e0:42e,e1:410,e2:411,e3:426,e4:414,e5:415,\
            e6:424,e7:413,e8:425,e9:418,ea:419,eb:41a,ec:41b,ed:41c,ee:41d,ef:41e,f0:41f,f1:42f,f2:420,\
            f3:421,f4:422,f5:423,f6:416,f7:412,f8:42c,f9:42b,fa:417,fb:428,fc:42d,fd:429,fe:427,ff:42a",
        },
    ),
    (
        &["cp1251", "windows-1251", "win-1251"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            80:402,81:403,82:201a,83:453,84:201e,85:2026,86:2020,87:2021,88:20ac,89:2030,8a:409,8b:2039,\
            8c:40a,8d:40c,8e:40b,8f:40f,90:452,91:2018,92:2019,93:201c,94:201d,95:2022,96:2013,97:2014,\
            99:2122,9a:459,9b:203a,9c:45a,9d:45c,9e:45b,9f:45f,a0:a0,a1:40e,a2:45e,a3:408,a4:a4,a6:a6,\
            a7:a7,a8:401,a9:a9,aa:404,ab:ab,ac:ac,ad:ad,ae:ae,af:407,b0:b0,b1:b1,b2:406,b3:456,b5:b5,\
            b6:b6,b7:b7,b8:451,b9:2116,ba:454,bb:bb,bc:458,bd:405,be:455,bf:457,c0:410,c1:411,c2:412,\
            c3:413,c4:414,c5:415,c6:416,c7:417,c8:418,c9:419,ca:41a,cb:41b,cc:41c,cd:41d,ce:41e,cf:41f,\
            d0:420,d1:421,d2:422,d3:423,d4:424,d5:425,d6:426,d7:427,d8:428,d9:429,da:42a,db:42b,dc:42c,\
            dd:42d,de:42e,df:42f,e0:430,e1:431,e2:432,e3:433,e4:434,e5:435,e6:436,e7:437,e8:438,e9:439,\
            ea:43a,eb:43b,ec:43c,ed:43d,ee:43e,ef:43f,f0:440,f1:441,f2:442,f3:443,f4:444,f5:445,f6:446,\
            f7:447,f8:448,f9:449,fa:44a,fb:44b,fc:44c,fd:44d,fe:44e,ff:44f",
        },
    ),
    (
        &["iso8859-5", "iso-8859-5"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            a0:a0,a1:401,a2:402,a3:403,a4:404,a5:405,a6:406,a7:407,a8:408,a9:409,aa:40a,ab:40b,ac:40c,\
            ad:ad,ae:40e,af:40f,b0:410,b1:411,b2:412,b3:413,b4:414,b5:415,b6:416,b7:417,b8:418,b9:419,\
            ba:41a,bb:41b,bc:41c,bd:41d,be:41e,bf:41f,c0:420,c1:421,c2:422,c3:423,c4:424,c5:425,c6:426,\
            c7:427,c8:428,c9:429,ca:42a,cb:42b,cc:42c,cd:42d,ce:42e,cf:42f,d0:430,d1:431,d2:432,d3:433,\
            d4:434,d5:435,d6:436,d7:437,d8:438,d9:439,da:43a,db:43b,dc:43c,dd:43d,de:43e,df:43f,e0:440,\
            e1:441,e2:442,e3:443,e4:444,e5:445,e6:446,e7:447,e8:448,e9:449,ea:44a,eb:44b,ec:44c,ed:44d,\
            ee:44e,ef:44f,f0:2116,f1:451,f2:452,f3:453,f4:454,f5:455,f6:456,f7:457,f8:458,f9:459,fa:45a,\
            fb:45b,fc:45c,fd:a7,fe:45e,ff:45f",
        },
    ),
    (
        &["cp866", "866", "ibm866"],
        Charset::Map {
            first_ascii: 0,
            pairs: "\
            80:410,81:411,82:412,83:413,84:414,85:415,86:416,87:417,88:418,89:419,8a:41a,8b:41b,8c:41c,\
            8d:41d,8e:41e,8f:41f,90:420,91:421,92:422,93:423,94:424,95:425,96:426,97:427,98:428,99:429,\
            9a:42a,9b:42b,9c:42c,9d:42d,9e:42e,9f:42f,a0:430,a1:431,a2:432,a3:433,a4:434,a5:435,a6:436,\
            a7:437,a8:438,a9:439,aa:43a,ab:43b,ac:43c,ad:43d,ae:43e,af:43f,b0:2591,b1:2592,b2:2593,\
            b3:2502,b4:2524,b5:2561,b6:2562,b7:2556,b8:2555,b9:2563,ba:2551,bb:2557,bc:255d,bd:255c,\
            be:255b,bf:2510,c0:2514,c1:2534,c2:252c,c3:251c,c4:2500,c5:253c,c6:255e,c7:255f,c8:255a,\
            c9:2554,ca:2569,cb:2566,cc:2560,cd:2550,ce:256c,cf:2567,d0:2568,d1:2564,d2:2565,d3:2559,\
            d4:2558,d5:2552,d6:2553,d7:256b,d8:256a,d9:2518,da:250c,db:2588,dc:2584,df:2580,e0:440,\
            e1:441,e2:442,e3:443,e4:444,e5:445,e6:446,e7:447,e8:448,e9:449,ea:44a,eb:44b,ec:44c,ed:44d,\
            ee:44e,ef:44f,f0:401,f1:451,f2:404,f3:454,f4:407,f5:457,f6:40e,f7:45e,f8:b0,fa:b7,fb:221a,\
            fc:2116,fd:a4,ff:a0",
        },
    ),
    (
        &["macroman"],
        Charset::Map {
            first_ascii: 32,
            pairs: "\
            80:c4,81:c5,82:c7,83:c9,84:d1,85:d6,86:dc,87:e1,88:e0,89:e2,8a:e4,8b:e3,8c:e5,8d:e7,8e:e9,\
            8f:e8,90:ea,91:eb,92:ed,93:ec,94:ee,95:ef,96:f1,97:f3,98:f2,99:f4,9a:f6,9b:f5,9c:fa,9d:f9,\
            9e:fb,9f:fc,a0:2020,a1:b0,a2:a2,a3:a3,a4:a7,a5:2022,a6:b6,a7:df,a8:ae,a9:a9,aa:2122,ab:b4,\
            ac:a8,ad:2260,ae:c6,af:d8,b0:221e,b1:b1,b2:2264,b3:2265,b4:a5,b5:b5,b6:2202,b7:2211,b8:220f,\
            b9:3c0,ba:222b,bb:aa,bc:ba,bd:3a9,be:e6,bf:f8,c0:bf,c1:a1,c2:ac,c3:221a,c4:192,c5:2248,\
            c7:ab,c8:bb,c9:2026,ca:a0,cb:c0,cc:c3,cd:d5,ce:152,cf:153,d0:2013,d1:2014,d2:201c,d3:201d,\
            d4:2018,d5:2019,d6:f7,d7:25ca,d8:ff,d9:178,da:2044,db:20ac,dc:2039,dd:203a,de:fb01,df:fb02,\
            e0:2021,e1:b7,e2:201a,e3:201e,e4:2030,e5:c2,e6:ca,e7:c1,e8:cb,e9:c8,ea:cd,eb:ce,ec:cf,ed:cc,\
            ee:d3,ef:d4,f1:d2,f2:da,f3:db,f4:d9,f5:131,f6:2c6,f7:2dc,f8:af,f9:2d8,fa:2d9,fb:2da,fc:b8,\
            fd:2dd,fe:2db,ff:2c7",
        },
    ),
];

/// Parses a hexadecimal number of the tables above.
fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).expect("the tables hold hexadecimal numbers")
}

/// Encodes an entity table for the runtime.
pub(super) fn encode_entities(table: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in table.split(',') {
        let (codes, name) = entry.split_once(':').expect("an entity is codes:name");
        let (first, second) = match codes.split_once('-') {
            Some((first, second)) => (hex(first), hex(second)),
            None => (hex(codes), 0),
        };
        assert!(first < 1 << 24 && second < 1 << 16 && !name.is_empty() && name.len() < 256);
        out.push(name.len() as u8);
        out.extend_from_slice(&first.to_le_bytes()[..3]);
        out.extend_from_slice(&second.to_le_bytes()[..2]);
        out.extend_from_slice(name.as_bytes());
    }
    // The end marker, and room for the four-byte load that reads a code point.
    out.extend_from_slice(&[0; 8]);
    out
}

/// Encodes the charset names as `length, id, name` records ended by a zero length.
pub(super) fn encode_charset_names() -> Vec<u8> {
    let mut out = Vec::new();
    let mut single_byte = CHARSET_LATIN1;
    for (names, charset) in CHARSETS {
        let id = match charset {
            Charset::Utf8 => CHARSET_UTF8,
            Charset::Multibyte => CHARSET_MULTIBYTE,
            Charset::Latin1 | Charset::Map { .. } => {
                single_byte += 1;
                single_byte - 1
            }
        };
        for name in *names {
            out.push(name.len() as u8);
            out.push(id);
            out.extend_from_slice(name.as_bytes());
        }
    }
    out.push(0);
    out
}

/// Returns the code point of every byte of a single-byte charset.
fn byte_code_points(charset: &Charset) -> Option<[u16; 256]> {
    let (first_ascii, pairs) = match charset {
        Charset::Utf8 | Charset::Multibyte => return None,
        Charset::Latin1 => (0, None),
        Charset::Map { first_ascii, pairs } => (*first_ascii, Some(*pairs)),
    };
    let mut byte_of = std::collections::BTreeMap::new();
    for byte in first_ascii..128 {
        byte_of.insert(u32::from(byte), byte);
    }
    match pairs {
        None => {
            for byte in 128..=255u8 {
                byte_of.insert(u32::from(byte), byte);
            }
        }
        Some(pairs) => {
            for pair in pairs.split(',') {
                let (byte, code_point) = pair.split_once(':').expect("a map entry is byte:codepoint");
                byte_of.insert(hex(code_point), hex(byte) as u8);
            }
        }
    }
    let mut table = [UNMAPPED; 256];
    for (code_point, byte) in byte_of {
        table[usize::from(byte)] = code_point as u16;
    }
    Some(table)
}

/// Encodes the single-byte charset maps, in charset id order from `CHARSET_LATIN1`.
pub(super) fn encode_charset_maps() -> Vec<u8> {
    let mut out = Vec::new();
    for (_, charset) in CHARSETS {
        if let Some(table) = byte_code_points(charset) {
            for code_point in table {
                out.extend_from_slice(&code_point.to_le_bytes());
            }
        }
    }
    out
}

/// Encodes a comma-separated name list as `length, name` records ended by a zero length.
pub(super) fn encode_names(names: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for name in names.split(',') {
        out.push(u8::try_from(name.len()).expect("an entity name is short"));
        out.extend_from_slice(name.as_bytes());
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the tables keep php-src's sizes and encode to walkable records.
    #[test]
    fn entity_tables_encode_every_entry() {
        for (table, entries) in [(ENTITIES_HTML401, 253), (ENTITIES_HTML5, 1511), (SPECIAL_APOS, 5)] {
            assert_eq!(table.split(',').count(), entries);
            let encoded = encode_entities(table);
            let mut at = 0;
            let mut seen = 0;
            while encoded[at] != 0 {
                at += ENTITY_HEADER_BYTES + usize::from(encoded[at]);
                seen += 1;
            }
            assert_eq!(seen, entries);
            assert_eq!(encoded.len(), at + 8);
        }
    }

    /// Verifies an entity keeps its code points and name.
    #[test]
    fn an_entity_encodes_its_code_points_and_name() {
        assert_eq!(
            encode_entities("3c-20d2:nvlt")[..10],
            [4, 0x3c, 0, 0, 0xd2, 0x20, b'n', b'v', b'l', b't']
        );
    }

    /// Verifies the single-byte charsets are numbered from ISO-8859-1 and each has a map.
    #[test]
    fn single_byte_charsets_are_numbered_in_map_order() {
        let names = encode_charset_names();
        let latin1 = names.windows(10).position(|window| window == b"iso-8859-1").expect("latin1");
        assert_eq!(names[latin1 - 1], CHARSET_LATIN1);
        let maps = encode_charset_maps();
        assert_eq!(maps.len(), 8 * CHARSET_MAP_BYTES);
        let macroman = names.windows(8).position(|window| window == b"macroman").expect("macroman");
        assert_eq!(usize::from(names[macroman - 1]), CHARSET_LATIN1 as usize + 7);
    }

    /// Verifies no two code points of a charset share a byte, so a map loses nothing.
    #[test]
    fn charset_maps_place_each_character_on_its_own_byte() {
        for (names, charset) in CHARSETS {
            let Some(table) = byte_code_points(charset) else { continue };
            let mapped = table.iter().filter(|code_point| **code_point != UNMAPPED).count();
            let expected = match charset {
                Charset::Latin1 => 256,
                Charset::Map { first_ascii, pairs } => {
                    let upper: std::collections::BTreeSet<&str> =
                        pairs.split(',').map(|pair| pair.split_once(':').expect("pair").1).collect();
                    128 - usize::from(*first_ascii) + upper.len()
                }
                _ => unreachable!(),
            };
            assert_eq!(mapped, expected, "{names:?}");
        }
        let cp1252 = byte_code_points(&CHARSETS[4].1).expect("cp1252");
        assert_eq!(cp1252[0x80], 0x20ac);
        assert_eq!(cp1252[0x81], UNMAPPED);
    }
}

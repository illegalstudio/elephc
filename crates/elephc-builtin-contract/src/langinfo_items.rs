//! Purpose:
//! The `nl_langinfo()` item numbers of every supported libc: one table that the constant
//! catalog, the constant values and the runtime's item check all read.
//!
//! Called from:
//! - `crate::catalog_constants_locale` (names and target support).
//! - `crate::core_constants::core_environment_constant()` (values for a target).
//! - The compiler's `__rt_nl_langinfo` emitter (the items it accepts).
//!
//! Key details:
//! - The order is PHP 8.5's stub order (`basic_functions.stub.php`), where each item is
//!   declared under `#ifdef`: PHP defines only the items its libc has.
//! - glibc numbers an item `(category << 16) | index`; `DECIMAL_POINT`/`RADIXCHAR` and
//!   `THOUSANDS_SEP`/`THOUSEP` are the same item. Apple's BSD libc numbers 0 to 56 and lacks
//!   the monetary and numeric items, `ERA_YEAR`, `DECIMAL_POINT`, `THOUSANDS_SEP` and
//!   `GROUPING`, which PHP built there therefore does not define.

/// One item: its PHP name, its glibc number, and its Apple number when Apple's libc has it.
pub type LanginfoItem = (&'static str, i64, Option<i64>);

/// Every `nl_langinfo()` item PHP 8.5 can define, in stub order.
pub const LANGINFO_ITEMS: &[LanginfoItem] = &[
    ("ABDAY_1", 131072, Some(14)),
    ("ABDAY_2", 131073, Some(15)),
    ("ABDAY_3", 131074, Some(16)),
    ("ABDAY_4", 131075, Some(17)),
    ("ABDAY_5", 131076, Some(18)),
    ("ABDAY_6", 131077, Some(19)),
    ("ABDAY_7", 131078, Some(20)),
    ("DAY_1", 131079, Some(7)),
    ("DAY_2", 131080, Some(8)),
    ("DAY_3", 131081, Some(9)),
    ("DAY_4", 131082, Some(10)),
    ("DAY_5", 131083, Some(11)),
    ("DAY_6", 131084, Some(12)),
    ("DAY_7", 131085, Some(13)),
    ("ABMON_1", 131086, Some(33)),
    ("ABMON_2", 131087, Some(34)),
    ("ABMON_3", 131088, Some(35)),
    ("ABMON_4", 131089, Some(36)),
    ("ABMON_5", 131090, Some(37)),
    ("ABMON_6", 131091, Some(38)),
    ("ABMON_7", 131092, Some(39)),
    ("ABMON_8", 131093, Some(40)),
    ("ABMON_9", 131094, Some(41)),
    ("ABMON_10", 131095, Some(42)),
    ("ABMON_11", 131096, Some(43)),
    ("ABMON_12", 131097, Some(44)),
    ("MON_1", 131098, Some(21)),
    ("MON_2", 131099, Some(22)),
    ("MON_3", 131100, Some(23)),
    ("MON_4", 131101, Some(24)),
    ("MON_5", 131102, Some(25)),
    ("MON_6", 131103, Some(26)),
    ("MON_7", 131104, Some(27)),
    ("MON_8", 131105, Some(28)),
    ("MON_9", 131106, Some(29)),
    ("MON_10", 131107, Some(30)),
    ("MON_11", 131108, Some(31)),
    ("MON_12", 131109, Some(32)),
    ("AM_STR", 131110, Some(5)),
    ("PM_STR", 131111, Some(6)),
    ("D_T_FMT", 131112, Some(1)),
    ("D_FMT", 131113, Some(2)),
    ("T_FMT", 131114, Some(3)),
    ("T_FMT_AMPM", 131115, Some(4)),
    ("ERA", 131116, Some(45)),
    ("ERA_YEAR", 131117, None),
    ("ERA_D_T_FMT", 131120, Some(47)),
    ("ERA_D_FMT", 131118, Some(46)),
    ("ERA_T_FMT", 131121, Some(48)),
    ("ALT_DIGITS", 131119, Some(49)),
    ("INT_CURR_SYMBOL", 262144, None),
    ("CURRENCY_SYMBOL", 262145, None),
    ("CRNCYSTR", 262159, Some(56)),
    ("MON_DECIMAL_POINT", 262146, None),
    ("MON_THOUSANDS_SEP", 262147, None),
    ("MON_GROUPING", 262148, None),
    ("POSITIVE_SIGN", 262149, None),
    ("NEGATIVE_SIGN", 262150, None),
    ("INT_FRAC_DIGITS", 262151, None),
    ("FRAC_DIGITS", 262152, None),
    ("P_CS_PRECEDES", 262153, None),
    ("P_SEP_BY_SPACE", 262154, None),
    ("N_CS_PRECEDES", 262155, None),
    ("N_SEP_BY_SPACE", 262156, None),
    ("P_SIGN_POSN", 262157, None),
    ("N_SIGN_POSN", 262158, None),
    ("DECIMAL_POINT", 65536, None),
    ("RADIXCHAR", 65536, Some(50)),
    ("THOUSANDS_SEP", 65537, None),
    ("THOUSEP", 65537, Some(51)),
    ("GROUPING", 65538, None),
    ("YESEXPR", 327680, Some(52)),
    ("NOEXPR", 327681, Some(53)),
    ("YESSTR", 327682, Some(54)),
    ("NOSTR", 327683, Some(55)),
    ("CODESET", 14, Some(0)),
];

/// The targets that define the glibc-only items.
pub const GLIBC_TARGETS: &[&str] = &["linux-aarch64", "linux-x86_64"];

/// The number of item `name` on Apple's libc (`apple`) or glibc, or `None` when that libc does
/// not have it or `name` is not an item.
pub fn langinfo_item(name: &str, apple: bool) -> Option<i64> {
    let (_, glibc, apple_number) = LANGINFO_ITEMS.iter().find(|(item, _, _)| *item == name)?;
    if apple { *apple_number } else { Some(*glibc) }
}

/// The distinct item numbers `nl_langinfo()` accepts on Apple's libc (`apple`) or glibc,
/// ascending.
pub fn langinfo_valid_items(apple: bool) -> Vec<i64> {
    let mut items: Vec<i64> = LANGINFO_ITEMS
        .iter()
        .filter_map(|(_, glibc, apple_number)| if apple { *apple_number } else { Some(*glibc) })
        .collect();
    items.sort_unstable();
    items.dedup();
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the table against the numbers PHP 8.5 reports on glibc and Apple's header.
    #[test]
    fn langinfo_items_match_the_libc_headers() {
        assert_eq!(LANGINFO_ITEMS.len(), 76);
        assert_eq!(langinfo_item("ABDAY_1", false), Some(131_072));
        assert_eq!(langinfo_item("ABDAY_1", true), Some(14));
        assert_eq!(langinfo_item("CODESET", false), Some(14));
        assert_eq!(langinfo_item("CODESET", true), Some(0));
        assert_eq!(langinfo_item("CRNCYSTR", true), Some(56));
        assert_eq!(langinfo_item("INT_CURR_SYMBOL", false), Some(262_144));
        assert_eq!(langinfo_item("INT_CURR_SYMBOL", true), None);
        assert_eq!(langinfo_item("DECIMAL_POINT", false), langinfo_item("RADIXCHAR", false));
        assert_eq!(LANGINFO_ITEMS.iter().filter(|(_, _, apple)| apple.is_none()).count(), 19);
    }

    /// Verifies the accepted item sets: aliases collapse on glibc, Apple takes 0 to 56.
    #[test]
    fn langinfo_valid_items_are_distinct_per_libc() {
        assert_eq!(langinfo_valid_items(false).len(), 74);
        assert_eq!(langinfo_valid_items(true), (0..=56).collect::<Vec<_>>());
    }
}

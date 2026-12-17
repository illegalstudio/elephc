//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of system, including date year, date full format, and date time format.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

#[path = "preg_capture_types.rs"]
mod preg_capture_types;
#[path = "preg_match_all_review.rs"]
mod preg_match_all_review;

// --- Date/time functions ---

/// Verifies `date("Y", timestamp)` returns the correct 4-digit year for a known UTC timestamp.
#[test]
fn test_date_year() {
    let out = compile_and_run("<?php echo date(\"Y\", 1700000000);");
    assert_eq!(out, "2023");
}

/// Verifies `date("Y-m-d", timestamp)` formats a date as ISO 8601 date string for a known UTC timestamp.
#[test]
fn test_date_full_format() {
    let out = compile_and_run("<?php echo date(\"Y-m-d\", 1700000000);");
    assert_eq!(out, "2023-11-14");
}

/// Verifies `date("H:i:s", timestamp)` formats time as zero-padded HH:MM:SS; exact
/// output is timezone-dependent so the test validates the format pattern rather than the value.
#[test]
fn test_date_time_format() {
    let out = compile_and_run("<?php echo date(\"H:i:s\", 1700000000);");
    // The exact output depends on the timezone, but it should have the format HH:MM:SS
    let out_trimmed = out.trim();
    assert_eq!(out_trimmed.len(), 8);
    assert_eq!(&out_trimmed[2..3], ":");
    assert_eq!(&out_trimmed[5..6], ":");
}

/// Verifies `date("j", timestamp)` day-of-month without zero padding is in range 1–31.
#[test]
fn test_date_day_no_padding() {
    let out = compile_and_run("<?php echo date(\"j\", 1700000000);");
    let val: i32 = out.trim().parse().unwrap();
    assert!(val >= 1 && val <= 31);
}

/// Verifies `date("A", timestamp)` returns uppercase "AM" or "PM" for a known UTC timestamp.
#[test]
fn test_date_am_pm() {
    let out = compile_and_run("<?php echo date(\"A\", 1700000000);");
    assert!(out == "AM" || out == "PM");
}

/// Verifies `date("a", timestamp)` returns lowercase "am" or "pm" for a known UTC timestamp.
#[test]
fn test_date_am_pm_lower() {
    let out = compile_and_run("<?php echo date(\"a\", 1700000000);");
    assert!(out == "am" || out == "pm");
}

/// Verifies `date("U", timestamp)` returns the raw Unix timestamp as a decimal string.
#[test]
fn test_date_unix_timestamp() {
    let out = compile_and_run("<?php echo date(\"U\", 1700000000);");
    assert_eq!(out, "1700000000");
}

/// Verifies `date("D", timestamp)` returns a 3-letter abbreviated weekday name for a known UTC timestamp.
#[test]
fn test_date_short_day() {
    let out = compile_and_run("<?php echo date(\"D\", 1700000000);");
    let valid_days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    assert!(valid_days.contains(&out.as_str()), "Got: {}", out);
}

/// Verifies `date("M", timestamp)` returns the 3-letter abbreviated month name for a known UTC timestamp (Nov).
#[test]
fn test_date_short_month() {
    let out = compile_and_run("<?php echo date(\"M\", 1700000000);");
    assert_eq!(out, "Nov");
}

/// Verifies `date("N", timestamp)` returns ISO 8601 day of week (1=Monday … 7=Sunday) in range 1–7.
#[test]
fn test_date_iso_day_of_week() {
    let out = compile_and_run("<?php echo date(\"N\", 1700000000);");
    let val: i32 = out.trim().parse().unwrap();
    assert!(val >= 1 && val <= 7);
}

/// Verifies `date("g", timestamp)` returns 12-hour hour without zero padding (1–12) for a known UTC timestamp.
#[test]
fn test_date_12_hour() {
    let out = compile_and_run("<?php echo date(\"g\", 1700000000);");
    let val: i32 = out.trim().parse().unwrap();
    assert!(val >= 1 && val <= 12);
}

/// Verifies `date()` accepts literal characters (e.g. "/") in the format string and passes them through verbatim.
#[test]
fn test_date_literal_text() {
    let out = compile_and_run("<?php echo date(\"Y/m/d\", 1700000000);");
    assert_eq!(out, "2023/11/14");
}

/// Verifies `date("y")` returns the zero-padded two-digit year. Built via `mktime()` so the
/// timestamp round-trips through the same local timezone and the result is machine-independent.
#[test]
fn test_date_two_digit_year() {
    let out = compile_and_run("<?php echo date(\"y\", mktime(0, 0, 0, 6, 15, 2024));");
    assert_eq!(out, "24");
}

/// Verifies `date("h")` returns the zero-padded 12-hour clock value, mapping 15:00 → "03"
/// and midnight → "12". Uses `mktime()` for a timezone-independent round-trip.
#[test]
fn test_date_12_hour_padded() {
    let out = compile_and_run(
        "<?php echo date(\"h\", mktime(15, 30, 0, 6, 15, 2024)) . date(\"h\", mktime(0, 0, 0, 6, 15, 2024));",
    );
    assert_eq!(out, "0312");
}

/// Verifies `date("w")` returns the numeric weekday with Sunday=0; 2024-06-15 is a Saturday → "6".
#[test]
fn test_date_numeric_weekday() {
    let out = compile_and_run("<?php echo date(\"w\", mktime(12, 0, 0, 6, 15, 2024));");
    assert_eq!(out, "6");
}

/// Verifies `date("z")` returns the zero-based day of year: Jan 1 → "0" and 2024-03-01 → "60"
/// (31 January + 29 leap February days). Uses `mktime()` for a timezone-independent round-trip.
#[test]
fn test_date_day_of_year() {
    let out = compile_and_run(
        "<?php echo date(\"z\", mktime(0, 0, 0, 1, 1, 2024)) . \"|\" . date(\"z\", mktime(12, 0, 0, 3, 1, 2024));",
    );
    assert_eq!(out, "0|60");
}

/// Verifies `date("S")` appends the correct English ordinal suffix, covering the st/nd/rd cases,
/// the 11–13 "th" exception, and the 21 → "st" wrap. Combined with `j` to mirror typical usage.
#[test]
fn test_date_ordinal_suffix() {
    let out = compile_and_run(
        "<?php \
echo date(\"jS\", mktime(12, 0, 0, 6, 1, 2024)) . \"|\" \
. date(\"jS\", mktime(12, 0, 0, 6, 2, 2024)) . \"|\" \
. date(\"jS\", mktime(12, 0, 0, 6, 3, 2024)) . \"|\" \
. date(\"jS\", mktime(12, 0, 0, 6, 11, 2024)) . \"|\" \
. date(\"jS\", mktime(12, 0, 0, 6, 21, 2024));",
    );
    assert_eq!(out, "1st|2nd|3rd|11th|21st");
}

/// Verifies `date("t")` returns the number of days in the month, including the leap-year
/// February adjustment (29 vs 28) and the 30/31-day months.
#[test]
fn test_date_days_in_month() {
    let out = compile_and_run(
        "<?php \
echo date(\"t\", mktime(12, 0, 0, 2, 15, 2024)) . \"|\" \
. date(\"t\", mktime(12, 0, 0, 2, 15, 2023)) . \"|\" \
. date(\"t\", mktime(12, 0, 0, 4, 15, 2024)) . \"|\" \
. date(\"t\", mktime(12, 0, 0, 1, 15, 2024));",
    );
    assert_eq!(out, "29|28|30|31");
}

/// Verifies `date("L")` returns the leap-year flag, exercising the divisible-by-4 (2024 → 1),
/// common-year (2023 → 0), and divisible-by-400 (2000 → 1) branches of the leap-year rule.
#[test]
fn test_date_leap_year_flag() {
    let out = compile_and_run(
        "<?php \
echo date(\"L\", mktime(12, 0, 0, 6, 15, 2024)) \
. date(\"L\", mktime(12, 0, 0, 6, 15, 2023)) \
. date(\"L\", mktime(12, 0, 0, 6, 15, 2000));",
    );
    assert_eq!(out, "101");
}

/// Verifies `date("W")` returns the zero-padded ISO-8601 week number for a mid-year date
/// (2024-06-15 is in ISO week 24).
#[test]
fn test_date_iso_week() {
    let out = compile_and_run("<?php echo date(\"W\", mktime(12, 0, 0, 6, 15, 2024));");
    assert_eq!(out, "24");
}

/// Verifies `date("W")`/`date("o")` at the year boundaries, where the ISO week-numbering year
/// differs from the calendar year: 2024-12-31 is in week 01 of 2025; 2021-01-01 is in week 53 of
/// 2020; 2023-01-01 is in week 52 of 2022.
#[test]
fn test_date_iso_week_year_boundaries() {
    let out = compile_and_run(
        "<?php \
echo date(\"W\", mktime(12, 0, 0, 12, 31, 2024)) . \"/\" . date(\"o\", mktime(12, 0, 0, 12, 31, 2024)) . \"|\" \
. date(\"W\", mktime(12, 0, 0, 1, 1, 2021)) . \"/\" . date(\"o\", mktime(12, 0, 0, 1, 1, 2021)) . \"|\" \
. date(\"W\", mktime(12, 0, 0, 1, 1, 2023)) . \"/\" . date(\"o\", mktime(12, 0, 0, 1, 1, 2023));",
    );
    assert_eq!(out, "01/2025|53/2020|52/2022");
}

/// Verifies `gmdate()` formats a fixed timestamp in UTC. 1700000000 is 2023-11-14 22:13:20 UTC,
/// so the result is exact and machine-timezone-independent (unlike `date()`).
#[test]
fn test_gmdate_full_format() {
    let out = compile_and_run("<?php echo gmdate(\"Y-m-d H:i:s\", 1700000000);");
    assert_eq!(out, "2023-11-14 22:13:20");
}

/// Verifies `gmdate()` uses UTC regardless of the machine timezone: the Unix epoch (0) formats
/// to 1970-01-01 00:00:00, which would shift a day/hour under `date()` in a non-UTC zone.
#[test]
fn test_gmdate_epoch_is_utc() {
    let out = compile_and_run("<?php echo gmdate(\"Y-m-d H:i:s\", 0);");
    assert_eq!(out, "1970-01-01 00:00:00");
}

/// Regression: `gmdate("T")` must report `"GMT"` (PHP's UTC abbreviation for the GMT path) on every
/// target, while `date("T")` in the UTC default zone reports `"UTC"`. macOS `gmtime()` sets
/// `tm_zone = "UTC"`, so the gmdate path now emits the literal `"GMT"` instead of trusting libc.
#[test]
fn test_gmdate_t_token_is_gmt() {
    let out = compile_and_run(
        "<?php date_default_timezone_set(\"UTC\"); echo gmdate(\"T\", 0), \"|\", date(\"T\", 0);",
    );
    assert_eq!(out, "GMT|UTC");
}

/// Verifies `gmdate()` formats the leap day 2024-02-29 (timestamp 1709251199 = 23:59:59 UTC).
#[test]
fn test_gmdate_leap_day() {
    let out = compile_and_run("<?php echo gmdate(\"Y-m-d\", 1709251199);");
    assert_eq!(out, "2024-02-29");
}

/// Verifies the newly added specifiers (`y`, `n`, `j`, `g`, `i`, `A`) resolve through `gmdate()`
/// against a fixed UTC timestamp (2023-11-14 22:13:20 → 10:13 PM in 12-hour form).
#[test]
fn test_gmdate_new_specifiers() {
    let out = compile_and_run("<?php echo gmdate(\"y n j g i A\", 1700000000);");
    assert_eq!(out, "23 11 14 10 13 PM");
}

/// Verifies the calendar specifiers (`N`, `w`, `z`, `t`, `L`) through `gmdate()`: 2023-11-14 is a
/// Tuesday (N=2, w=2), day-of-year 317, November has 30 days, and 2023 is not a leap year.
#[test]
fn test_gmdate_calendar_specifiers() {
    let out = compile_and_run("<?php echo gmdate(\"N w z t L\", 1700000000);");
    assert_eq!(out, "2 2 317 30 0");
}

/// Verifies `gmdate()` is recognized case-insensitively like every PHP builtin (`GmDate`).
#[test]
fn test_gmdate_case_insensitive() {
    let out = compile_and_run("<?php echo GmDate(\"Y-m-d\", 1700000000);");
    assert_eq!(out, "2023-11-14");
}

/// Verifies a backslash in the format string escapes the next character so it is emitted
/// literally — here the ISO 8601 literal `T` between the date and time parts.
#[test]
fn test_date_format_escape_iso8601() {
    let out = compile_and_run("<?php echo gmdate('Y-m-d\\TH:i:s', 1700000000);");
    assert_eq!(out, "2023-11-14T22:13:20");
}

/// Verifies escaped specifier letters are emitted literally inside words (`\o\f` → "of"),
/// while unescaped specifiers still expand (`jS` → "14th", `F` → "November").
#[test]
fn test_date_format_escape_words() {
    let out = compile_and_run("<?php echo gmdate('jS \\o\\f F', 1700000000);");
    assert_eq!(out, "14th of November");
}

/// Verifies an escaped specifier is a literal while the same unescaped letter still expands:
/// `\Y` → "Y" but `Y` → "2023".
#[test]
fn test_date_format_escaped_vs_real_specifier() {
    let out = compile_and_run("<?php echo gmdate('\\Y=Y', 1700000000);");
    assert_eq!(out, "Y=2023");
}

/// Verifies escapes work through `date()` too: an all-literal escaped format is timezone
/// independent, so `\Y\e\s` renders "Yes" regardless of the machine timezone.
#[test]
fn test_date_format_escape_all_literal() {
    let out = compile_and_run("<?php echo date('\\Y\\e\\s', 1700000000);");
    assert_eq!(out, "Yes");
}

/// Verifies `mktime()` constructs a timestamp for a given date (2000-01-01 00:00:00) and
/// `date("Y-m-d")` formats it back to the same date.
#[test]
fn test_mktime() {
    let out = compile_and_run(
        "<?php
$ts = mktime(0, 0, 0, 1, 1, 2000);
echo date(\"Y-m-d\", $ts);
",
    );
    assert_eq!(out, "2000-01-01");
}

/// Verifies `mktime`/`gmmktime` handle years before 1900 (which libc rejects) via a 400-year
/// Gregorian-cycle shift, matching PHP's negative timestamps; an in-range year (1900) is unchanged.
#[test]
fn test_mktime_pre_1900() {
    let out = compile_and_run(
        "<?php
date_default_timezone_set(\"UTC\");
echo mktime(0, 0, 0, 3, 15, 1850), \"|\", date(\"Y-m-d\", mktime(0, 0, 0, 3, 15, 1850)), \"|\",
     gmmktime(0, 0, 0, 7, 4, 1776), \"|\", gmdate(\"Y-m-d\", gmmktime(0, 0, 0, 7, 4, 1776)), \"|\",
     mktime(0, 0, 0, 1, 1, 1900);
",
    );
    assert_eq!(out, "-3780518400|1850-03-15|-6106060800|1776-07-04|-2208988800");
}

/// Verifies `mktime()`/`gmmktime()` apply PHP's two-digit-year shorthand: years
/// 0-69 map to 2000-2069, years 70-100 map to 1970-2000, and years >= 101 are
/// taken literally (101 stays year 101, not 2001).
#[test]
fn test_mktime_2digit_year() {
    let out = compile_and_run(
        "<?php
date_default_timezone_set(\"UTC\");
echo mktime(0, 0, 0, 1, 1, 99), \"|\", date(\"Y\", mktime(0, 0, 0, 1, 1, 99)), \"|\",
     mktime(0, 0, 0, 1, 1, 50), \"|\", date(\"Y\", mktime(0, 0, 0, 1, 1, 50)), \"|\",
     mktime(0, 0, 0, 1, 1, 70), \"|\", mktime(0, 0, 0, 1, 1, 69), \"|\",
     gmmktime(0, 0, 0, 6, 15, 99);
",
    );
    assert_eq!(out, "915148800|1999|2524608000|2050|0|3124224000|929404800");
}

/// Verifies `mktime(hour, minute, second, month, day, year)` preserves the full time down to the second.
#[test]
fn test_mktime_specific_time() {
    let out = compile_and_run(
        "<?php
$ts = mktime(12, 30, 45, 6, 15, 2024);
echo date(\"H:i:s\", $ts);
",
    );
    assert_eq!(out, "12:30:45");
}

/// Regression: `mktime()` must unbox `Mixed`/`Union` arguments before building the timestamp.
/// Heterogeneous-array values (`$a["d"]`, `$b["mo"]`) are boxed Mixed cells; before the fix the
/// emitter pushed the boxed pointer as a raw integer, producing wildly wrong timestamps. The
/// subtraction is timezone-independent (both calls use the same zone), so the result must be 0.
#[test]
fn test_mktime_unboxes_mixed_args() {
    let out = compile_and_run(
        r#"<?php
$a = ["d" => 15, "tag" => "x"];
$b = ["mo" => 6, "tag" => "y"];
echo mktime(0, 0, 0, $b["mo"], $a["d"], 2020) - mktime(0, 0, 0, 6, 15, 2020);
"#,
    );
    assert_eq!(out, "0");
}

/// Regression: `date()` must unbox a `Mixed`/`Union` timestamp argument before formatting.
/// `$a["ts"]` is a boxed Mixed cell; before the fix the emitter passed the boxed pointer as the
/// raw timestamp. Comparing `date(..., Mixed)` to `date(..., literal)` is timezone-independent.
#[test]
fn test_date_unboxes_mixed_timestamp() {
    let out = compile_and_run(
        r#"<?php
$a = ["ts" => 0, "tag" => "x"];
echo date("Y", $a["ts"]) === date("Y", 0) ? "ok" : "bad";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("YYYY-MM-DD")` parses a plain ISO date string.
#[test]
fn test_strtotime_date() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("2000-01-01");
echo date("Y-m-d", $ts);
"#,
    );
    assert_eq!(out, "2000-01-01");
}

/// Verifies `strtotime("YYYY-MM-DD HH:MM:SS")` parses a full datetime with seconds.
#[test]
fn test_strtotime_datetime() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("2024-06-15 12:30:45");
echo date("Y-m-d H:i:s", $ts);
"#,
    );
    assert_eq!(out, "2024-06-15 12:30:45");
}

/// Verifies `strtotime("YYYY-MM-DD HH:MM")` (no seconds) pads seconds to :00.
#[test]
fn test_strtotime_datetime_without_seconds() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("2024-06-15 12:30");
echo date("Y-m-d H:i:s", $ts);
"#,
    );
    assert_eq!(out, "2024-06-15 12:30:00");
}

/// Verifies `strtotime` accepts both uppercase "T" and lowercase "t" as datetime separators.
#[test]
fn test_strtotime_datetime_t_separator() {
    let out = compile_and_run(
        r#"<?php
$upper = strtotime("2024-06-15T12:00:00");
$lower = strtotime("2024-06-15t12:30");
echo date("Y-m-d H:i:s", $upper) . ",";
echo date("Y-m-d H:i:s", $lower);
"#,
    );
    assert_eq!(out, "2024-06-15 12:00:00,2024-06-15 12:30:00");
}

/// Verifies `strtotime` returns `false` (PHP's failure value) for malformed ISO-like strings
/// that have extra junk after the datetime; a strict `=== false` check distinguishes failure
/// from any valid timestamp.
#[test]
fn test_strtotime_rejects_malformed_iso_datetime() {
    let out = compile_and_run(
        r#"<?php
echo (strtotime("2024-06-15 12:30:45 extra") === false ? "F" : "x") . ",";
echo (strtotime("2024-06-15abc") === false ? "F" : "x") . ",";
echo (strtotime("2024-06-15 12:30x") === false ? "F" : "x") . ",";
echo (strtotime("2024-06-15 12") === false ? "F" : "x") . ",";
echo (strtotime("2024/06/15") === false ? "F" : "x") . ",";
echo (strtotime("2024-0x-15") === false ? "F" : "x");
"#,
    );
    assert_eq!(out, "F,F,F,F,F,F");
}

/// Verifies the strtotime() failure value is `false`, not `-1`: a failed parse echoes as the
/// empty string and satisfies `=== false`, while `-1` remains a real timestamp — one second
/// before the epoch — reachable via an explicit UTC date string.
#[test]
fn test_strtotime_false_on_failure_minus_one_is_valid() {
    let out = compile_and_run(
        r#"<?php
echo strtotime("complete garbage"), "|";
echo (strtotime("complete garbage") === false ? "1" : "0"), "|";
echo strtotime("1969-12-31 23:59:59 UTC"), "|";
echo (strtotime("1969-12-31 23:59:59 UTC") === -1 ? "1" : "0");
"#,
    );
    assert_eq!(out, "|1|-1|1");
}

/// Verifies a round-trip: `mktime` and `strtotime("YYYY-MM-DD HH:MM:SS")` produce identical timestamps.
#[test]
fn test_strtotime_mktime_roundtrip() {
    let out = compile_and_run(
        r#"<?php
$ts1 = mktime(10, 30, 0, 3, 25, 2024);
$ts2 = strtotime("2024-03-25 10:30:00");
if ($ts1 == $ts2) {
    echo "match";
}
"#,
    );
    assert_eq!(out, "match");
}

/// Verifies the 2-argument `strtotime(modifier, base)`: `"now"` relative to a base timestamp
/// returns the base unchanged (timezone-independent).
#[test]
fn test_strtotime_base_now_returns_base() {
    let out = compile_and_run("<?php echo strtotime(\"now\", 1700000000);");
    assert_eq!(out, "1700000000");
}

/// Verifies `strtotime("+2 hours", base)` offsets from the supplied base timestamp. 2023-11-14
/// is clear of any DST transition, so the result is exactly base + 7200 in every timezone.
#[test]
fn test_strtotime_base_hour_offset() {
    let out = compile_and_run("<?php echo strtotime(\"+2 hours\", 1700000000);");
    assert_eq!(out, "1700007200");
}

/// Verifies `strtotime("+1 day", base)` offsets a whole day from the base (DST-free date, so
/// exactly base + 86400 in every timezone).
#[test]
fn test_strtotime_base_day_offset() {
    let out = compile_and_run("<?php echo strtotime(\"+1 day\", 1700000000);");
    assert_eq!(out, "1700086400");
}

/// Verifies the `@<timestamp>` epoch form returns the literal UNIX timestamp (UTC, no parsing
/// against the current time).
#[test]
fn test_strtotime_epoch() {
    let out = compile_and_run("<?php echo strtotime(\"@1700000000\");");
    assert_eq!(out, "1700000000");
}

/// Verifies the `@<timestamp>` epoch form accepts zero and negative (pre-epoch) values.
#[test]
fn test_strtotime_epoch_zero_and_negative() {
    let out = compile_and_run("<?php echo strtotime(\"@0\"), \"|\", strtotime(\"@-5\");");
    assert_eq!(out, "0|-5");
}

/// Verifies the `@<timestamp>` epoch form truncates a fractional part (matching PHP).
#[test]
fn test_strtotime_epoch_truncates_fraction() {
    let out = compile_and_run("<?php echo strtotime(\"@1700000000.999\");");
    assert_eq!(out, "1700000000");
}

/// Verifies a malformed epoch (`@` with no digits) reports strtotime's `false` failure value.
#[test]
fn test_strtotime_epoch_invalid() {
    let out = compile_and_run("<?php echo strtotime(\"@abc\") === false ? \"F\" : \"x\";");
    assert_eq!(out, "F");
}

/// Verifies what may follow the digits of an `@<timestamp>` (issue #390).
///
/// PHP parses the tail with its full grammar, and because the timestamp already set the zone,
/// one more timezone token (`(`? letters{1,6} `)`?) is only a warning and the timestamp stands;
/// separators (` `, `,`, `.`) are skipped. A second token, a digit, 7+ letters, or an empty
/// parenthesis is an error. Every expected line is PHP 8.5.10's.
#[test]
fn test_strtotime_epoch_accepts_one_trailing_timezone_token() {
    let out = compile_and_run(
        r#"<?php
foreach (["@123abc", "@1579089600 UTC", "@123.45abc", "@123 456", "@12.9.9", "@123 abc", "@123x",
    "@123 (UTC)", "@123(UTC", "@123UTC)", "@123 abcdef", "@123.45.", "@123 .", "@123,", "@123 UTC .",
    "@123 abcdefg", "@123 foo bar", "@123a1", "@123 (", "@123 ()", "@123 UTC(", "@-5abc"] as $s) {
    echo $s, "=", var_export(strtotime($s), true), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "@123abc=123\n@1579089600 UTC=1579089600\n@123.45abc=123\n@123 456=false\n\
         @12.9.9=false\n@123 abc=123\n@123x=123\n@123 (UTC)=123\n@123(UTC=123\n\
         @123UTC)=123\n@123 abcdef=123\n@123.45.=123\n@123 .=123\n@123,=123\n\
         @123 UTC .=123\n@123 abcdefg=false\n@123 foo bar=false\n@123a1=false\n\
         @123 (=false\n@123 ()=false\n@123 UTC(=false\n@-5abc=-5\n"
    );
}

/// Verifies the number rules of `@<timestamp>` (issue #390): only a `-` sign, a fraction of 1 to
/// 6 digits, a negative fractional value flooring (`@-5.5` is `-6`), and a magnitude outside the
/// `i64` range answering `false`. Every expected line is PHP 8.5.10's.
#[test]
fn test_strtotime_epoch_sign_fraction_and_range_rules() {
    let out = compile_and_run(
        r#"<?php
foreach (["@123.", "@123.123456", "@123.1234567", "@+5", "@ 5", "@-5.5", "@-5.000000", "@-0.5", "@-0",
    "@9223372036854775807", "@9223372036854775808", "@-9223372036854775809", "@18446744073709551616"] as $s) {
    echo $s, "=", var_export(strtotime($s), true), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "@123.=false\n@123.123456=123\n@123.1234567=false\n@+5=false\n@ 5=false\n\
         @-5.5=-6\n@-5.000000=-5\n@-0.5=-1\n@-0=0\n\
         @9223372036854775807=9223372036854775807\n@9223372036854775808=false\n\
         @-9223372036854775809=false\n@18446744073709551616=false\n"
    );
}

/// Verifies `@<timestamp>` at the edges of the 64-bit range answers exactly what PHP 8.5.10
/// answers there.
///
/// Two of these are easy to get wrong. A genuine `i64::MIN` result (`@-9223372036854775808`,
/// and `@-9223372036854775807.5` flooring onto it) is a timestamp, not the runtime's failure
/// sentinel, so it must not turn into `false`. And a fraction below `i64::MIN`
/// (`@-9223372036854775808.5`) is `9223372036854775807` in PHP: timelib floors it by taking one
/// more second off `i64::MIN`, which wraps, and this pins that PHP value. The results are echoed
/// rather than `var_export()`ed because PHP writes `PHP_INT_MIN` there as `-9223372036854775807-1`.
#[test]
fn test_strtotime_epoch_range_edges_match_php() {
    let out = compile_and_run(
        r#"<?php
foreach (["@9223372036854775807", "@9223372036854775807.5", "@9223372036854775807.999999",
    "@-9223372036854775807", "@-9223372036854775807.5", "@-9223372036854775807.000001",
    "@-9223372036854775808", "@-9223372036854775808.000000", "@-9223372036854775808.5",
    "@-9223372036854775808.000001", "@-9223372036854775808.9 UTC"] as $s) {
    $r = strtotime($s);
    echo $s, "=", $r === false ? "false" : $r, "\n";
}
"#,
    );
    assert_eq!(
        out,
        "@9223372036854775807=9223372036854775807\n\
         @9223372036854775807.5=9223372036854775807\n\
         @9223372036854775807.999999=9223372036854775807\n\
         @-9223372036854775807=-9223372036854775807\n\
         @-9223372036854775807.5=-9223372036854775808\n\
         @-9223372036854775807.000001=-9223372036854775808\n\
         @-9223372036854775808=-9223372036854775808\n\
         @-9223372036854775808.000000=-9223372036854775808\n\
         @-9223372036854775808.5=9223372036854775807\n\
         @-9223372036854775808.000001=9223372036854775807\n\
         @-9223372036854775808.9 UTC=9223372036854775807\n"
    );
}

/// Verifies ISO dates with a one-digit month or day (`2020-1-5`, issue #390), alone and with the
/// time and zone suffixes the padded form accepts, keeping PHP's field bounds and normalization.
/// Every expected line is PHP 8.5.10's (in UTC).
#[test]
fn test_strtotime_accepts_one_digit_month_and_day() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set('UTC');
foreach (["2020-1-5", "2020-01-5", "2020-1-05", "2020-9-9 23:59:59", "2020-1-5 10:30", "2020-1-5T10:30",
    "2020-1-5t10:30:15", "2020-1-5 10:30 UTC", "2020-1-5 10:30:15 +02:00", "2020-1-5Z", "2020-0-5",
    "2020-1-0", "2020-2-30", "2020-13-5", "2020-1-32", "2020-1-5 25:00", "2020-1-", "2020--5", "2020-1-005"] as $s) {
    $r = strtotime($s);
    echo $s, "=", $r === false ? "false" : gmdate("Y-m-d H:i:s", $r), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "2020-1-5=2020-01-05 00:00:00\n2020-01-5=2020-01-05 00:00:00\n\
         2020-1-05=2020-01-05 00:00:00\n2020-9-9 23:59:59=2020-09-09 23:59:59\n\
         2020-1-5 10:30=2020-01-05 10:30:00\n2020-1-5T10:30=2020-01-05 10:30:00\n\
         2020-1-5t10:30:15=2020-01-05 10:30:15\n2020-1-5 10:30 UTC=2020-01-05 10:30:00\n\
         2020-1-5 10:30:15 +02:00=2020-01-05 08:30:15\n2020-1-5Z=2020-01-05 00:00:00\n\
         2020-0-5=2019-12-05 00:00:00\n2020-1-0=2019-12-31 00:00:00\n\
         2020-2-30=2020-03-01 00:00:00\n2020-13-5=false\n2020-1-32=false\n\
         2020-1-5 25:00=false\n2020-1-=false\n2020--5=false\n2020-1-005=false\n"
    );
}

/// Verifies the American `MM/DD/YYYY` slash-date form. The result is built with `mktime` and
/// reformatted with `date()`, so the date round-trips through the local zone (machine-independent).
#[test]
fn test_strtotime_slash_date() {
    let out = compile_and_run("<?php echo date(\"Y-m-d\", strtotime(\"12/25/2024\"));");
    assert_eq!(out, "2024-12-25");
}

/// Verifies single-digit month/day slash dates (`M/D/YYYY`).
#[test]
fn test_strtotime_slash_single_digit() {
    let out = compile_and_run("<?php echo date(\"Y-m-d\", strtotime(\"1/5/2024\"));");
    assert_eq!(out, "2024-01-05");
}

/// Verifies PHP's 2-digit-year windowing for slash dates: `24` → 2024 but `70` → 1970.
#[test]
fn test_strtotime_slash_two_digit_year() {
    let out = compile_and_run(
        "<?php echo date(\"Y\", strtotime(\"12/25/24\")) . \"|\" . date(\"Y\", strtotime(\"12/25/70\"));",
    );
    assert_eq!(out, "2024|1970");
}

/// Verifies a slash date with an `HH:MM` time suffix sets the clock.
#[test]
fn test_strtotime_slash_with_time() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d H:i:s\", strtotime(\"6/15/2024 8:05\"));",
    );
    assert_eq!(out, "2024-06-15 08:05:00");
}

/// Verifies a slash date with an out-of-range month is rejected with the `false` failure value.
#[test]
fn test_strtotime_slash_rejects_bad_month() {
    let out = compile_and_run("<?php echo strtotime(\"13/01/2024\") === false ? \"F\" : \"x\";");
    assert_eq!(out, "F");
}

/// Verifies the textual day-first form `D Month Y` (full month name).
#[test]
fn test_strtotime_textual_day_first() {
    let out = compile_and_run("<?php echo date(\"Y-m-d\", strtotime(\"25 December 2024\"));");
    assert_eq!(out, "2024-12-25");
}

/// Verifies the textual month-first form `Month D, Y` (with and without the comma).
#[test]
fn test_strtotime_textual_month_first() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d\", strtotime(\"December 25, 2024\")) . \"|\" . date(\"Y-m-d\", strtotime(\"December 25 2024\"));",
    );
    assert_eq!(out, "2024-12-25|2024-12-25");
}

/// Verifies abbreviated and mixed-case month names parse (matching is case-insensitive).
#[test]
fn test_strtotime_textual_abbrev_and_case() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d\", strtotime(\"25 Dec 2024\")) . \"|\" . date(\"Y-m-d\", strtotime(\"25 DECEMBER 2024\"));",
    );
    assert_eq!(out, "2024-12-25|2024-12-25");
}

/// Verifies a textual date with an `HH:MM` time suffix sets the clock.
#[test]
fn test_strtotime_textual_with_time() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d H:i:s\", strtotime(\"25 December 2024 14:30\"));",
    );
    assert_eq!(out, "2024-12-25 14:30:00");
}

/// Verifies a textual date with an out-of-range day is normalized by `mktime` (`31 feb` → Mar 2),
/// matching PHP (no day validation for textual dates).
#[test]
fn test_strtotime_textual_normalizes_overflow() {
    let out = compile_and_run("<?php echo date(\"Y-m-d\", strtotime(\"31 feb 2024\"));");
    assert_eq!(out, "2024-03-02");
}

/// Verifies the day-first textual path falls back to the relative-offset parser when the word
/// after the number is a unit rather than a month: `strtotime("2 weeks", base)` = base + 14 days.
#[test]
fn test_strtotime_textual_offset_fallback() {
    let out = compile_and_run("<?php echo strtotime(\"2 weeks\", 1700000000);");
    assert_eq!(out, "1701209600");
}

/// Regression: `date()` accepts a boxed `Mixed` format argument (a `foreach` loop variable over a
/// string array) by coercing it through `__rt_mixed_cast_string` instead of rejecting it with
/// "date format for PHP type Mixed". Each format must render against the same fixed timestamp.
#[test]
fn test_date_mixed_format_from_foreach() {
    let out = compile_and_run(
        "<?php $fmts = [\"Y-m-d\", \"H:i:s\", \"D\"]; foreach ($fmts as $f) { echo date($f, 1700000000), \"|\"; }",
    );
    assert_eq!(out, "2023-11-14|22:13:20|Tue|");
}

/// Regression: `gmdate()` likewise accepts a boxed `Mixed` format argument, rendering the instant
/// in UTC for each format pulled from a `foreach` over a string array.
#[test]
fn test_gmdate_mixed_format_from_foreach() {
    let out = compile_and_run(
        "<?php $fmts = [\"Y-m-d\", \"H:i:s\"]; foreach ($fmts as $f) { echo gmdate($f, 1700000000), \"|\"; }",
    );
    assert_eq!(out, "2023-11-14|22:13:20|");
}

/// Regression: `strtotime()` accepts a boxed `Mixed` datetime argument (a `foreach` loop variable
/// over a string array) by coercing it to a string, instead of failing with
/// "strtotime for PHP type Mixed".
#[test]
fn test_strtotime_mixed_datetime_from_foreach() {
    let out = compile_and_run(
        "<?php $strs = [\"2020-01-01\", \"@1000000000\"]; foreach ($strs as $s) { echo strtotime($s), \"|\"; }",
    );
    assert_eq!(out, "1577836800|1000000000|");
}

/// Regression: `strtotime()` rejects ISO date/time fields whose value is outside PHP/timelib's
/// per-field regex bounds (month ≤ 12, day ≤ 31, hour ≤ 24, minute ≤ 59, second ≤ 60) by returning
/// `false`, instead of silently normalizing them through `mktime`. In-range calendar overflow such
/// as `02-30` must still normalize, and month/day `0` must still be accepted as PHP does.
#[test]
fn test_strtotime_rejects_out_of_range_iso_fields() {
    let src = "<?php $c = [\"2026-13-45\", \"2026-12-32\", \"2026-01-01 25:00:00\", \
        \"2026-01-01 12:60:00\", \"2026-01-01 12:00:61\"]; \
        foreach ($c as $s) { $r = strtotime($s . \" UTC\"); echo ($r === false) ? \"F\" : \"T\"; }";
    assert_eq!(compile_and_run(src), "FFFFF");
}

/// Regression companion: ISO date/time values that PHP accepts must keep working — month/day `0`
/// (normalized to the adjacent day), in-range calendar overflow (`02-30` → Mar 2), the `24:00`
/// hour, and the leap `:60` second all parse to a concrete timestamp rather than `false`.
#[test]
fn test_strtotime_accepts_in_range_and_normalized_iso_fields() {
    let src = "<?php $c = [\"2026-00-10 00:00:00 UTC\", \"2026-02-30 00:00:00 UTC\", \
        \"2026-01-01 24:00:00 UTC\", \"2026-01-01 12:00:60 UTC\"]; \
        foreach ($c as $s) { $r = strtotime($s); echo ($r === false) ? \"F\" : \"T\"; }";
    assert_eq!(compile_and_run(src), "TTTT");
}

/// Verifies `first/last day of this month` resolve to day 1 and the month's last day. The base is
/// built with `mktime` so the result round-trips through the local zone (machine-independent).
#[test]
fn test_strtotime_first_last_day_of_this_month() {
    let out = compile_and_run(
        "<?php $b = mktime(0, 0, 0, 6, 15, 2024); echo date(\"Y-m-d\", strtotime(\"first day of this month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"last day of this month\", $b));",
    );
    assert_eq!(out, "2024-06-01|2024-06-30");
}

/// Verifies the month modifiers `next` and `last`/`previous` shift the target month.
#[test]
fn test_strtotime_first_last_day_of_other_month() {
    let out = compile_and_run(
        "<?php $b = mktime(0, 0, 0, 6, 15, 2024); echo date(\"Y-m-d\", strtotime(\"first day of next month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"last day of next month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"last day of previous month\", $b));",
    );
    assert_eq!(out, "2024-07-01|2024-07-31|2024-05-31");
}

/// Verifies `first/last day of` preserves the base time of day (it only changes the calendar day).
#[test]
fn test_strtotime_first_day_preserves_time() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d H:i:s\", strtotime(\"first day of this month\", mktime(14, 30, 45, 6, 15, 2024)));",
    );
    assert_eq!(out, "2024-06-01 14:30:45");
}

/// Verifies that routing `last` through the first/last-day strategy still falls back to the
/// weekday parser, so `last monday` keeps working (2024-06-15 is a Saturday → the 10th).
#[test]
fn test_strtotime_last_weekday_still_works() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d\", strtotime(\"last monday\", mktime(0, 0, 0, 6, 15, 2024)));",
    );
    assert_eq!(out, "2024-06-10");
}

/// Verifies `nth weekday of <modifier> month`: the first, second, and last Monday of June 2024
/// (the 3rd, 10th, and 24th). Anchored with `mktime` so it round-trips through the local zone.
#[test]
fn test_strtotime_nth_weekday_of_month() {
    let out = compile_and_run(
        "<?php $b = mktime(12, 0, 0, 6, 15, 2024); echo date(\"Y-m-d\", strtotime(\"first monday of this month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"second monday of this month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"last monday of this month\", $b));",
    );
    assert_eq!(out, "2024-06-03|2024-06-10|2024-06-24");
}

/// Verifies the month modifier and other weekdays/ordinals: `last friday of this month` (28th),
/// `third tuesday of next month` (2024-07-16), and `last sunday of last month` (2024-05-26).
#[test]
fn test_strtotime_nth_weekday_modifiers() {
    let out = compile_and_run(
        "<?php $b = mktime(12, 0, 0, 6, 15, 2024); echo date(\"Y-m-d\", strtotime(\"last friday of this month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"third tuesday of next month\", $b)) . \"|\" . date(\"Y-m-d\", strtotime(\"last sunday of last month\", $b));",
    );
    assert_eq!(out, "2024-06-28|2024-07-16|2024-05-26");
}

/// Verifies a `fifth` occurrence that overflows the month rolls into the next month, matching
/// PHP: June 2024 has only four Mondays, so `fifth monday of this month` is 2024-07-01.
#[test]
fn test_strtotime_nth_weekday_overflow() {
    let out = compile_and_run(
        "<?php echo date(\"Y-m-d\", strtotime(\"fifth monday of this month\", mktime(12, 0, 0, 6, 15, 2024)));",
    );
    assert_eq!(out, "2024-07-01");
}

/// Verifies nth-weekday resets the time to midnight (unlike `first day of`, which preserves it).
#[test]
fn test_strtotime_nth_weekday_resets_time() {
    let out = compile_and_run(
        "<?php echo date(\"H:i:s\", strtotime(\"first monday of this month\", mktime(14, 30, 45, 6, 15, 2024)));",
    );
    assert_eq!(out, "00:00:00");
}

/// Verifies `strtotime("now")` returns a timestamp within a few seconds of the current time.
#[test]
fn test_strtotime_now() {
    let out = compile_and_run(
        r#"<?php
$t = time();
$s = strtotime("now");
if ($s >= $t - 2 && $s <= $t + 2) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime` is case-insensitive: "NOW" (uppercase) is equivalent to "now".
#[test]
fn test_strtotime_now_uppercase() {
    let out = compile_and_run(
        r#"<?php
$t = time();
$s = strtotime("NOW");
if ($s >= $t - 2 && $s <= $t + 2) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("today")` resolves to 00:00:00 on the current day.
#[test]
fn test_strtotime_today_midnight() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("today");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "00:00:00");
}

/// Verifies `strtotime("midnight")` resolves to 00:00:00 on the current day.
#[test]
fn test_strtotime_midnight() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("midnight");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "00:00:00");
}

/// Verifies `strtotime` trims leading and trailing ASCII whitespace around the input string.
#[test]
fn test_strtotime_trims_ascii_whitespace() {
    let out = compile_and_run(
        "<?php $ts = strtotime(\"\\n\\t today \\n\"); echo date(\"H:i:s\", $ts);",
    );
    assert_eq!(out, "00:00:00");
}

/// Verifies `strtotime("tomorrow")` produces a timestamp 82800–90000 seconds ahead of "today"
/// (allowing ±1 hour for DST transitions).
#[test]
fn test_strtotime_tomorrow() {
    let out = compile_and_run(
        r#"<?php
$today = strtotime("today");
$tomorrow = strtotime("tomorrow");
$diff = $tomorrow - $today;
if ($diff >= 82800 && $diff <= 90000) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("yesterday")` produces a timestamp 82800–90000 seconds behind "today"
/// (allowing ±1 hour for DST transitions).
#[test]
fn test_strtotime_yesterday() {
    let out = compile_and_run(
        r#"<?php
$today = strtotime("today");
$yesterday = strtotime("yesterday");
$diff = $today - $yesterday;
if ($diff >= 82800 && $diff <= 90000) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("noon")` resolves to 12:00:00 on the current day.
#[test]
fn test_strtotime_noon() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("noon");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "12:00:00");
}

/// Verifies `strtotime` weekday keywords are case-insensitive: "Noon" (capitalized) is equivalent to "noon".
#[test]
fn test_strtotime_noon_capitalized() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("Noon");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "12:00:00");
}

/// Regression: ensures `time()` followed by `date()` does not crash due to a macOS TLS/tzset
/// interaction. A raw `gettimeofday` syscall skipped libc's lazy TLS init, causing `localtime`
/// to crash in `__findenv_locked` when `tzset` first read `environ`. The fix routes `__rt_time`
/// through libc `time(NULL)` on macOS arm64.
#[test]
fn test_time_then_localtime_regression() {
    // Regression: a raw macOS gettimeofday syscall in __rt_time used to skip libc's
    // lazy TLS/__findenv init, so any subsequent `localtime` chain crashed in
    // `__findenv_locked` when `tzset` first read `environ`. __rt_time now routes
    // through libc `time(NULL)` on macOS arm64 to keep that init coherent.
    let out = compile_and_run(
        r#"<?php
$now = time();
echo date("Y", $now);
"#,
    );
    let val: i32 = out.trim().parse().unwrap();
    assert!(val >= 2024, "expected current year >= 2024, got {}", out);
}

/// Verifies `strtotime` returns `false` for a non-parseable string like "garbage": the value
/// echoes as the empty string and satisfies a strict `=== false` comparison through a local.
#[test]
fn test_strtotime_invalid() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("garbage");
echo $ts, "|", ($ts === false ? "F" : "x");
"#,
    );
    assert_eq!(out, "|F");
}

/// Verifies `strtotime` rejects keywords and weekday names with trailing junk characters
/// (e.g. "today123", "today!", "Monday2", "next Monday2") by returning `false`.
#[test]
fn test_strtotime_rejects_keyword_and_weekday_suffix_junk() {
    let out = compile_and_run(
        r#"<?php
echo (strtotime("today123") === false ? "F" : "x") . ",";
echo (strtotime("today!") === false ? "F" : "x") . ",";
echo (strtotime("Monday2") === false ? "F" : "x") . ",";
echo (strtotime("next Monday2") === false ? "F" : "x");
"#,
    );
    assert_eq!(out, "F,F,F,F");
}

/// Verifies `strtotime("HH:MM")` (time-only, no seconds) parses and normalizes to HH:MM:00.
#[test]
fn test_strtotime_time_only_hhmm() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("14:30");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "14:30:00");
}

/// Verifies `strtotime("HH:MM:SS")` (time-only with seconds) preserves the full time.
#[test]
fn test_strtotime_time_only_hhmmss() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("09:15:42");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "09:15:42");
}

/// Verifies `strtotime` accepts single-digit hours (e.g. "9:30") and zero-pads to two digits.
#[test]
fn test_strtotime_time_only_single_digit_hour() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("9:30");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "09:30:00");
}

/// Verifies `strtotime` returns `false` for invalid time-only shapes (junk suffix, out-of-range values, malformed separator).
#[test]
fn test_strtotime_rejects_invalid_time_only_shapes() {
    let out = compile_and_run(
        r#"<?php
echo (strtotime("14:30abc") === false ? "F" : "x") . ",";
echo (strtotime("14:30:99") === false ? "F" : "x") . ",";
echo (strtotime("99:99") === false ? "F" : "x") . ",";
echo (strtotime("14:30:") === false ? "F" : "x");
"#,
    );
    assert_eq!(out, "F,F,F,F");
}

/// Verifies `strtotime` follows PHP's permissive upper-bound behavior for time-only inputs:
/// "24:59:60" is accepted and wraps to 01:00:00 the next day.
#[test]
fn test_strtotime_time_only_php_upper_bounds() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("24:59:60");
echo date("H:i:s", $ts);
"#,
    );
    assert_eq!(out, "01:00:00");
}

/// Verifies `strtotime("+1 hour")` produces a timestamp roughly 3600 seconds ahead of now (±10s tolerance).
#[test]
fn test_strtotime_offset_plus_one_hour() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+1 hour");
$diff = $ts - $now;
if ($diff >= 3590 && $diff <= 3610) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("-1 hour")` produces a timestamp roughly 3600 seconds behind now (±10s tolerance).
#[test]
fn test_strtotime_offset_minus_one_hour() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("-1 hour");
$diff = $now - $ts;
if ($diff >= 3590 && $diff <= 3610) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("1 hour ago")` produces a timestamp roughly 3600 seconds behind now (±10s tolerance).
#[test]
fn test_strtotime_offset_one_hour_ago() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("1 hour ago");
$diff = $now - $ts;
if ($diff >= 3590 && $diff <= 3610) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("a day ago")` produces a timestamp roughly 86400 seconds behind now
/// (allowing ±~1 hour for DST; range 82700–90100).
#[test]
fn test_strtotime_offset_article_day_ago() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("a day ago");
$diff = $now - $ts;
if ($diff >= 86400 - 3700 && $diff <= 86400 + 3700) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("an hour")` (article form) is equivalent to "+1 hour".
#[test]
fn test_strtotime_offset_article_an_hour() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("an hour");
$diff = $ts - $now;
if ($diff >= 3590 && $diff <= 3610) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("+30 seconds")` produces a timestamp roughly 30 seconds ahead of now (±2s tolerance).
#[test]
fn test_strtotime_offset_plus_30_seconds() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+30 seconds");
$diff = $ts - $now;
if ($diff >= 28 && $diff <= 32) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("+2 weeks")` produces a timestamp roughly 14 days ahead (1209600 seconds ±1 day for DST).
#[test]
fn test_strtotime_offset_plus_two_weeks() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+2 weeks");
$diff = $ts - $now;
// 14 days = 1209600 seconds, allow ±1 day for DST
if ($diff >= 1209600 - 3700 && $diff <= 1209600 + 3700) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime` handles relative future offsets with multiple terms: "+1 day 2 hours"
/// (≈93600 seconds ±1 hour for DST).
#[test]
fn test_strtotime_offset_composite() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+1 day 2 hours");
$diff = $ts - $now;
// 1 day + 2 hours = 93600 seconds, allow ±1 hour for DST
if ($diff >= 93600 - 3700 && $diff <= 93600 + 3700) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime` allows ASCII whitespace (including newlines) between relative offset terms.
#[test]
fn test_strtotime_offset_allows_ascii_whitespace_between_terms() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+1 day
2 hours");
$diff = $ts - $now;
if ($diff >= 93600 - 3700 && $diff <= 93600 + 3700) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("+1 month")` produces a timestamp roughly 28–31 days ahead (range 2400000–2678400 seconds).
#[test]
fn test_strtotime_offset_plus_one_month() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+1 month");
$diff = $ts - $now;
// 1 month ≈ 28..31 days = 2419200..2678400 seconds
if ($diff >= 2400000 && $diff <= 2700000) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("+1 minute")` produces a timestamp roughly 60 seconds ahead (±2s tolerance).
#[test]
fn test_strtotime_offset_plus_one_minute() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("+1 minute");
$diff = $ts - $now;
if ($diff >= 58 && $diff <= 62) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("Monday")` (full weekday name) resolves to the upcoming Monday.
#[test]
fn test_strtotime_weekday_monday() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("Monday");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Mon");
}

/// Verifies `strtotime` weekday names are case-insensitive: "monday" resolves the same as "Monday".
#[test]
fn test_strtotime_weekday_lowercase() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("monday");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Mon");
}

/// Verifies `strtotime("Mon")` (3-letter abbreviation) resolves to the upcoming Monday.
#[test]
fn test_strtotime_weekday_abbrev() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("Mon");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Mon");
}

/// Verifies `strtotime` with the current weekday name as input (e.g. date("l")) resolves to today.
#[test]
fn test_strtotime_current_weekday_is_today() {
    let out = compile_and_run(
        r#"<?php
$weekday = date("l");
$ts = strtotime($weekday);
if (date("Y-m-d", $ts) == date("Y-m-d")) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `strtotime("next Friday")` resolves to the Friday in the future.
#[test]
fn test_strtotime_next_friday() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("next Friday");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Fri");
}

/// Verifies `strtotime("last Sunday")` resolves to the Sunday in the past.
#[test]
fn test_strtotime_last_sunday() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("last Sunday");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Sun");
}

/// Verifies `strtotime("this Wednesday")` resolves to the Wednesday of the current week.
#[test]
fn test_strtotime_this_wednesday() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("this Wednesday");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Wed");
}

/// Regression for #391: `strtotime("next Mon")` with a short weekday abbreviation
/// after a modifier must correctly match the 3-letter abbreviation. On x86_64 the
/// weekday scan previously used a fixed length 16 instead of min(remaining, 16),
/// which could scan into zero-padded buffer tail. This test ensures the short
/// abbreviation after a modifier resolves correctly.
#[test]
fn test_strtotime_next_mon_abbrev() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("next Mon");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Mon");
}

/// Regression for #391: `strtotime("last Fri")` with a short weekday abbreviation
/// after a modifier must resolve to the previous Friday.
#[test]
fn test_strtotime_last_fri_abbrev() {
    let out = compile_and_run(
        r#"<?php
$ts = strtotime("last Fri");
echo date("D", $ts);
"#,
    );
    assert_eq!(out, "Fri");
}

/// Regression for #391: the Linux x86_64 weekday-modifier parser must pass
/// `min(end - weekday_cursor, 16)` to `match_word`, not a fixed 16-byte window.
#[test]
fn test_strtotime_x86_64_weekday_modifier_match_window_is_remaining_capped() {
    let target = Target::parse("linux-x86_64").expect("valid linux x86_64 target");
    let runtime_asm = elephc::codegen::generate_runtime_with_features(
        8_388_608,
        target,
        elephc::codegen::RuntimeFeatures::none(),
    );
    let modifier_block = asm_between_labels(
        &runtime_asm,
        "__rt_strtotime_weekdays_entry_linux_x86_64:",
        "__rt_strtotime_weekdays_direct_linux_x86_64:",
    );

    assert_asm_contains_ordered(
        modifier_block,
        &[
            "mov QWORD PTR [rsp + 112], rdi",
            "lea rdi, [rbp - 64]",
            "mov rcx, r10",
            "sub rcx, QWORD PTR [rsp + 112]",
            "mov r8, 16",
            "cmp rcx, r8",
            "cmovae rcx, r8",
            "call __rt_strtotime_match_word_linux_x86_64",
        ],
    );
    assert!(
        !modifier_block.contains("mov rcx, 16"),
        "weekday modifier path must not pass a fixed 16-byte window:\n{modifier_block}"
    );
}

/// Returns the assembly slice between two labels, including the start label and
/// excluding the end label.
fn asm_between_labels<'a>(asm: &'a str, start_label: &str, end_label: &str) -> &'a str {
    let start = asm
        .find(start_label)
        .unwrap_or_else(|| panic!("missing start label {start_label}"));
    let tail = &asm[start..];
    let end = tail
        .find(end_label)
        .unwrap_or_else(|| panic!("missing end label {end_label} after {start_label}"));
    &tail[..end]
}

/// Asserts that every assembly needle appears in the provided order.
fn assert_asm_contains_ordered(asm: &str, needles: &[&str]) {
    let mut cursor = 0;
    for needle in needles {
        let relative = asm[cursor..].find(needle).unwrap_or_else(|| {
            panic!("missing assembly line `{needle}` after byte {cursor}:\n{asm}")
        });
        cursor += relative + needle.len();
    }
}

/// Verifies `strtotime("3 days ago")` produces a timestamp roughly 3 days behind now
/// (259200 seconds ±1 hour for DST).
#[test]
fn test_strtotime_offset_3_days_ago() {
    let out = compile_and_run(
        r#"<?php
$now = time();
$ts = strtotime("3 days ago");
$diff = $now - $ts;
// 3 days = 259200, allow ±1 hour for DST
if ($diff >= 259200 - 3700 && $diff <= 259200 + 3700) echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies the relative `this/next/last <unit>` forms for non-week units: `this`=+0, `next`=+1,
/// `last`=-1 of the unit applied to the base timestamp (calendar arithmetic for month/year),
/// previously unsupported (returned -1). Also confirms the fall-back still parses
/// `next <weekday>` correctly (the unit intercept must not break the weekday strategy).
#[test]
fn test_strtotime_this_next_last_unit() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$b = 1710511800;
echo strtotime("next month", $b), "|", strtotime("last year", $b), "|",
     strtotime("this hour", $b), "|", strtotime("next day", $b), "|",
     strtotime("last minute", $b), "|", strtotime("next monday", $b);
"#,
    );
    assert_eq!(
        out,
        "1713190200|1678889400|1710511800|1710598200|1710511740|1710720000"
    );
}

/// Verifies the Monday-anchored `this/next/last week` relative forms: the result is the Monday
/// of this/next/last week (this = `-((ISO weekday)-1)` days; next/last add ±1 week) keeping the
/// time-of-day, per PHP. Base is a Friday (2024-03-15 14:10 UTC).
#[test]
fn test_strtotime_relative_week() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$b = 1710511800;
echo strtotime("this week", $b), "|", strtotime("next week", $b), "|",
     strtotime("last week", $b);
"#,
    );
    assert_eq!(out, "1710166200|1710771000|1709561400");
}

/// Verifies a trailing `UTC`/`GMT` word on ISO 8601 input is treated as explicit UTC (offset 0),
/// overriding a non-UTC default zone, while a bare parse still uses the default. Base default is
/// Europe/Paris (+02:00 in summer), so the bare value is offset from the UTC ones.
#[test]
fn test_strtotime_zone_word_utc_gmt() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo strtotime("2024-06-15 12:00:00 UTC"), "|", strtotime("2024-06-15 12:00:00 GMT"),
     "|", strtotime("2024-06-15 12:00:00");
"#,
    );
    assert_eq!(out, "1718452800|1718452800|1718445600");
}

/// Verifies `strtotime()` parses a trailing IANA timezone name (e.g. `America/New_York`,
/// `Europe/Paris`) and interprets the wall-clock in that zone, restoring the previous default
/// afterwards. June 15 is EDT (UTC-4) in New York and CEST (UTC+2) in Paris, so the two named
/// results bracket the bare parse, which keeps the default UTC zone — the bare case also proves
/// the zone scan ignores the digit-only time token (no letter) instead of treating it as a zone.
/// Requires IANA tzdata (present on macOS; mounted into the Linux test images).
#[test]
fn test_strtotime_iana_zone_name() {
    let out = compile_and_run(
        r#"<?php
echo strtotime("2024-06-15 12:00:00 America/New_York"), "|",
     strtotime("2024-06-15 12:00:00 Europe/Paris"), "|",
     strtotime("2024-06-15 12:00:00"), "|",
     date_default_timezone_get();
"#,
    );
    assert_eq!(out, "1718467200|1718445600|1718452800|UTC");
}

/// Verifies `strtotime()` honors an explicit trailing timezone offset in ISO 8601 input:
/// `+HH:MM`, `-HH:MM`, space-separated `+HHMM`, and `Z` (UTC). The wall-clock is interpreted
/// in the stated offset (so the result is offset from a bare parse), overriding the default
/// zone — confirmed by repeating `Z` and a bare parse under a non-UTC default. Previously these
/// returned -1.
#[test]
fn test_strtotime_iso_explicit_offset() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$a = strtotime("2024-06-15T12:00:00+02:00") . "|" . strtotime("2024-06-15T12:00:00-05:00")
   . "|" . strtotime("2024-06-15 12:00:00 +0200") . "|" . strtotime("2024-06-15T12:00:00Z")
   . "|" . strtotime("2024-06-15 12:00:00");
date_default_timezone_set("Europe/Paris");
echo $a . "|" . strtotime("2024-06-15T12:00:00Z") . "|" . strtotime("2024-06-15 12:00:00");
"#,
    );
    assert_eq!(
        out,
        "1718445600|1718470800|1718445600|1718452800|1718452800|1718452800|1718445600"
    );
}

/// Verifies `date()` with no timestamp argument uses the current time and returns a year >= 2024.
#[test]
fn test_date_current_time() {
    // date() with no timestamp should use current time
    let out = compile_and_run(
        "<?php $y = date(\"Y\"); $val = intval($y); if ($val >= 2024) { echo \"ok\"; }",
    );
    assert_eq!(out, "ok");
}

/// Verifies `date("l", timestamp)` returns the full weekday name (Monday…Sunday) for a known UTC timestamp.
#[test]
fn test_date_full_day_name() {
    let out = compile_and_run("<?php echo date(\"l\", 1700000000);");
    let valid_days = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    assert!(valid_days.contains(&out.as_str()), "Got: {}", out);
}

/// Verifies `date("F", timestamp)` returns the full month name ("November") for a known UTC timestamp.
#[test]
fn test_date_full_month_name() {
    let out = compile_and_run("<?php echo date(\"F\", 1700000000);");
    assert_eq!(out, "November");
}

/// Regression test for GitHub issue #9: `date("Y-m-d", 0)` must format Unix epoch
/// (1970-01-01 00:00:00 UTC), not return the current date.
#[test]
fn test_date_epoch_zero_timestamp() {
    // Regression test for GitHub issue #9: date("Y-m-d", 0) should format Unix epoch,
    // not return the current date. Timestamp 0 = 1970-01-01 00:00:00 UTC.
    let out = compile_and_run("<?php echo date(\"Y\", 0);");
    assert_eq!(out, "1970");
}

// --- JSON functions ---

/// Verifies `json_encode(int)` emits the decimal string representation without quotes.
#[test]
fn test_json_encode_int() {
    let out = compile_and_run("<?php echo json_encode(42);");
    assert_eq!(out, "42");
}

/// Verifies `json_encode("string")` emits a double-quoted JSON string.
#[test]
fn test_json_encode_string() {
    let out = compile_and_run(r#"<?php echo json_encode("hello");"#);
    assert_eq!(out, r#""hello""#);
}

/// Verifies `json_encode` escapes newline characters as `\n` in the output string.
#[test]
fn test_json_encode_string_with_escaping() {
    let out = compile_and_run("<?php echo json_encode(\"hello\\nworld\");");
    assert_eq!(out, r#""hello\nworld""#);
}

/// Verifies `json_encode` escapes interior double-quotes as `\"` in the output string.
#[test]
fn test_json_encode_string_with_quotes() {
    let out = compile_and_run(r#"<?php echo json_encode("say \"hi\"");"#);
    assert_eq!(out, r#""say \"hi\"""#);
}

/// Verifies an integer read through a gradual array boundary can supply JSON flags.
#[test]
fn test_json_encode_accepts_gradual_integer_flags() {
    let out = compile_and_run(
        r#"<?php
function encode_with_options(array $options): string {
    $flags = $options['flags'] ?? 0;
    return json_encode('a/b', $flags);
}
echo encode_with_options(['flags' => JSON_UNESCAPED_SLASHES]);
"#,
    );
    assert_eq!(out, r#""a/b""#);
}

/// Verifies `json_encode(true)` emits the JSON literal `true`.
#[test]
fn test_json_encode_bool_true() {
    let out = compile_and_run("<?php echo json_encode(true);");
    assert_eq!(out, "true");
}

/// Verifies `json_encode(false)` emits the JSON literal `false`.
#[test]
fn test_json_encode_bool_false() {
    let out = compile_and_run("<?php echo json_encode(false);");
    assert_eq!(out, "false");
}

/// Verifies `json_encode(null)` emits the JSON literal `null`.
#[test]
fn test_json_encode_null() {
    let out = compile_and_run("<?php echo json_encode(null);");
    assert_eq!(out, "null");
}

/// Verifies `json_encode([1, 2, 3])` emits a compact JSON array without whitespace.
#[test]
fn test_json_encode_int_array() {
    let out = compile_and_run("<?php echo json_encode([1, 2, 3]);");
    assert_eq!(out, "[1,2,3]");
}

/// Verifies `json_encode(["a", "b", "c"])` emits a compact JSON array of strings.
#[test]
fn test_json_encode_string_array() {
    let out = compile_and_run(r#"<?php echo json_encode(["a", "b", "c"]);"#);
    assert_eq!(out, r#"["a","b","c"]"#);
}

/// Verifies `json_encode` escapes `\n`, `\"`, and `\\` correctly inside string array elements.
#[test]
fn test_json_encode_string_array_with_escaping() {
    let out = compile_and_run("<?php echo json_encode([\"a\\n\", \"b\\\"\", \"c\\\\\"]);");
    assert_eq!(out, "[\"a\\n\",\"b\\\"\",\"c\\\\\"]");
}

/// Verifies `json_encode([42])` (single-element array) emits `[42]`.
#[test]
fn test_json_encode_single_element_array() {
    let out = compile_and_run("<?php $arr = [42]; echo json_encode($arr);");
    assert_eq!(out, "[42]");
}

/// Verifies `json_encode(["name" => "Alice", "age" => "30"])` emits a compact JSON object.
#[test]
fn test_json_encode_assoc() {
    let out = compile_and_run(r#"<?php echo json_encode(["name" => "Alice", "age" => "30"]);"#);
    assert_eq!(out, r#"{"name":"Alice","age":"30"}"#, "Got: {}", out);
}

/// Verifies `json_encode([1 => "one", "02" => "two"])` converts integer and string keys to JSON
/// property names and emits a compact object.
#[test]
fn test_json_encode_assoc_integer_keys() {
    let out = compile_and_run(r#"<?php echo json_encode([1 => "one", "02" => "two"]);"#);
    assert_eq!(out, r#"{"1":"one","02":"two"}"#);
}

/// Verifies `json_encode` with a mixed-value associative array (int, string, bool, null) emits
/// the correct JSON property names and values for each type.
#[test]
fn test_json_encode_assoc_mixed_values() {
    let out = compile_and_run(
        r#"<?php echo json_encode(["id" => 7, "name" => "Alice", "ok" => true, "note" => null]);"#,
    );
    assert_eq!(out, r#"{"id":7,"name":"Alice","ok":true,"note":null}"#);
}

/// Verifies `json_encode` correctly handles nested non-string-indexed arrays containing floats,
/// booleans, and empty objects; each type serializes to its JSON equivalent.
#[test]
fn test_json_encode_assoc_nested_nonstring_indexed_arrays() {
    let out = compile_and_run(
        r#"<?php
class Box {}
echo json_encode([
    "floats" => [1.5, 2.25],
    "bools" => [true, false],
    "objects" => [new Box()],
]);
"#,
    );
    assert_eq!(
        out,
        r#"{"floats":[1.5,2.25],"bools":[true,false],"objects":[{}]}"#
    );
}

/// Verifies `json_encode(3.14)` emits a JSON number; output starts with "3.14".
#[test]
fn test_json_encode_float() {
    let out = compile_and_run("<?php echo json_encode(3.14);");
    assert!(out.starts_with("3.14"), "Got: {}", out);
}

/// Regression: `json_encode` of floats needing exponential notation keeps PHP's
/// json layout — a lowercase `e` exponent (`1.0e+20`). The shared
/// `__rt_json_ftoa` now takes the exponent marker as a parameter so `serialize`
/// can emit `'E'`; this guards json's lowercase `'e'` against regressing.
/// Covers positive/negative mantissa, negative exponent, and a 3-digit exponent.
#[test]
fn test_json_encode_float_exponential_lowercase_e() {
    let out = compile_and_run(
        r#"<?php
echo json_encode(1e20), "\n";
echo json_encode(1.5e-10), "\n";
echo json_encode(-2.5e-8), "\n";
echo json_encode(1e100), "\n";
"#,
    );
    assert_eq!(out, "1.0e+20\n1.5e-10\n-2.5e-8\n1.0e+100\n");
}

/// Verifies `json_last_error()` returns 0 (JSON_ERROR_NONE) after a successful encode with no errors.
#[test]
fn test_json_last_error() {
    let out = compile_and_run("<?php echo json_last_error();");
    assert_eq!(out, "0");
}

/// Verifies `json_decode("\"hello\"")` decodes a JSON string to the plain PHP string "hello".
#[test]
fn test_json_decode_string() {
    let out = compile_and_run(r#"<?php echo json_decode("\"hello\"");"#);
    assert_eq!(out, "hello");
}

/// Verifies `json_decode("42")` decodes a JSON number to the PHP integer 42 (echoed as "42").
#[test]
fn test_json_decode_number() {
    let out = compile_and_run(r#"<?php echo json_decode("42");"#);
    assert_eq!(out, "42");
}

/// Verifies `json_decode("\"hello\\nworld\"")` correctly unescapes the newline character;
/// `strlen` returns 11 (5 + 1 + 5).
#[test]
fn test_json_decode_escaped() {
    let out = compile_and_run(r#"<?php $s = json_decode("\"hello\\nworld\""); echo strlen($s);"#);
    assert_eq!(out, "11"); // "hello" + newline + "world" = 11 chars
}

/// Verifies `json_decode("\"a\\\"b\\\\c\"")` correctly unescapes interior quote and backslash
/// to produce `a"b\c`.
#[test]
fn test_json_decode_escaped_quote_and_backslash() {
    let out = compile_and_run(r#"<?php echo json_decode("\"a\\\"b\\\\c\"");"#);
    assert_eq!(out, "a\"b\\c");
}

/// Verifies `json_decode` trims leading and trailing whitespace from the JSON input string.
#[test]
fn test_json_decode_trimmed_string() {
    let out = compile_and_run(r#"<?php echo json_decode("   \"hello\"   ");"#);
    assert_eq!(out, "hello");
}

/// Verifies `json_decode(" true ")` decodes the JSON literal `true`; PHP's bool→string coercion
/// causes `echo true` to print "1".
#[test]
fn test_json_decode_true_literal() {
    // PHP-faithful: json_decode("true") returns Mixed(bool=true), and
    // `echo true` prints "1" (PHP's bool→string coercion rule).
    let out = compile_and_run(r#"<?php echo json_decode(" true ");"#);
    assert_eq!(out, "1");
}

/// Verifies `json_decode(" null ")` decodes the JSON literal `null`; PHP's `echo null` produces
/// the empty string.
#[test]
fn test_json_decode_null_literal() {
    // PHP-faithful: json_decode("null") returns Mixed(null), and `echo null`
    // prints nothing (the empty string).
    let out = compile_and_run(r#"<?php echo json_decode("\nnull\t");"#);
    assert_eq!(out, "");
}

/// Verifies a JSON array round-trip: `json_decode(" [1, 2, 3] ")` returns a structural Mixed(array)
/// and `json_encode` produces the compact form `[1,2,3]`.
#[test]
fn test_json_decode_array_round_trip() {
    // json_decode now returns a structural Mixed(array) for non-empty
    // arrays; round-trip through json_encode produces the canonical
    // compact form (whitespace dropped, scalars re-encoded).
    let out = compile_and_run(r#"<?php echo json_encode(json_decode(" [1, 2, 3] "));"#);
    assert_eq!(out, "[1,2,3]");
}

/// Verifies a JSON object round-trip: `json_decode(" {\"a\": 1} ")` returns a structural Mixed(assoc)
/// and `json_encode` produces the compact form `{"a":1}`.
#[test]
fn test_json_decode_assoc_round_trip() {
    // json_decode now returns a structural Mixed(assoc) for non-empty
    // objects too; round-trip through json_encode produces the canonical
    // compact form.
    let out = compile_and_run(r#"<?php echo json_encode(json_decode(" {\"a\": 1} "));"#);
    assert_eq!(out, r#"{"a":1}"#);
}

/// Verifies `json_decode` decodes a JSON string containing an escaped solidus (`\/`) to `/`.
#[test]
fn test_json_decode_escaped_solidus() {
    let out = compile_and_run(r#"<?php echo json_decode("\"https:\\/\\/example.com\"");"#);
    assert_eq!(out, "https://example.com");
}

/// Verifies `json_decode("\"caf\u00e9\"")` decodes a BMP Unicode escape (Latin-1 Supplement) to the string "café".
#[test]
fn test_json_decode_unicode_bmp_latin1() {
    let out = compile_and_run(r#"<?php echo json_decode("\"caf\u00e9\"");"#);
    assert_eq!(out, "café");
}

/// Verifies `json_decode("\"\u4f60\u597d\"")` decodes two BMP Unicode escapes (CJK Unified Ideographs) to "你好".
#[test]
fn test_json_decode_unicode_bmp_multibyte() {
    let out = compile_and_run(r#"<?php echo json_decode("\"\u4f60\u597d\"");"#);
    assert_eq!(out, "你好");
}

/// Verifies `json_decode` decodes a JSON string containing a surrogate pair (`\ud83d\ude00`, emoji U+1F600)
/// to its UTF-8 representation (4 bytes); `strlen` returns 4.
#[test]
fn test_json_decode_unicode_surrogate_pair() {
    let out = compile_and_run(r#"<?php $s = json_decode("\"\ud83d\ude00\""); echo strlen($s);"#);
    assert_eq!(out, "4");
}

// --- Regex functions ---

/// Verifies a named capture group reaches `$matches` under both its name and its number.
///
/// PCRE2 numbers capture groups; PHP then writes each declared name immediately BEFORE the
/// numeric key it aliases, which makes `$matches` an ordered hash rather than a list. Building
/// that array as an indexed list dropped every string key SILENTLY — `preg_match()` still
/// returned 1 and the numbered groups still read back — so Symfony's YAML parser saw
/// `$values['key']` as null and reported every parsed file as empty.
///
/// The last two cases pin what must NOT change: a pattern with no declared name still produces a
/// plain list, and a failed match still produces an empty array.
#[test]
fn test_preg_match_populates_named_capture_groups() {
    let out = compile_and_run(
        r##"<?php
preg_match('#^(?P<k>\w+): (?P<v>\d+)$#', 'a: 1', $m);
echo implode(',', array_keys($m)), '|', $m['k'], $m['v'], $m[1], $m[2], '|', count($m), "\n";

preg_match('#(\w)(?P<mid>\w)(\w)#', 'abc', $m2);
echo implode(',', array_keys($m2)), '|', $m2['mid'], $m2[1], $m2[3], '|', count($m2), "\n";

preg_match("#(?<q>a)(?'r'b)#", 'ab', $m3);
echo implode(',', array_keys($m3)), '|', $m3['q'], $m3['r'], "\n";

preg_match('#^(?P<a>x)?(?P<b>y)$#', 'y', $m4);
echo implode(',', array_keys($m4)), '|[', $m4['a'], ']', $m4['b'], "\n";

preg_match('#^a: (\d+)$#', 'a: 1', $m5);
echo implode(',', array_keys($m5)), '|', $m5[1], '|', count($m5), "\n";

echo preg_match('#^(?P<k>\w+)$#', '!!', $m6), '|', count($m6), "\n";

foreach ($m as $key => $value) {
    echo $key, '=', $value, ';';
}
"##,
    );
    assert_eq!(
        out,
        "0,k,1,v,2|a1a1|5\n\
         0,1,mid,2,3|bac|5\n\
         0,q,1,r,2|ab\n\
         0,a,1,b,2|[]y\n\
         0,1|1|2\n\
         0|0\n\
         0=a: 1;k=a;1=a;v=1;2=1;"
    );
}

/// Verifies a compiled pattern is reused across calls without sharing any match state.
///
/// Compiled patterns are cached for the life of the process, as php's PCRE cache keeps them, so
/// this pins what the cache must never change: one pattern under two modifier sets is two
/// patterns; a pattern run again from inside a `preg_replace_callback()` callback on the SAME
/// pattern leaves the outer match's captures alone; named groups and a MARK read from a cached
/// pattern are the ones of the current match; and patterns past the cache's capacity still match,
/// on their first run and on their second.
#[test]
fn test_preg_compiled_pattern_is_shared_but_match_state_is_not() {
    let out = compile_and_run(
        r##"<?php
for ($i = 0; $i < 3; $i++) {
    echo preg_match('/abc/', 'xABCx'), preg_match('/abc/i', 'xABCx'), preg_match('/^b$/m', "a\nb"), preg_match('/^b$/', "a\nb"), "\n";
}
echo preg_replace_callback('/(\d+)-(\w+)/', function ($m) {
    preg_match('/(\d+)-(\w+)/', 'inner 7-zz', $inner);
    return '[' . $m[2] . ':' . $m[1] . '|' . $inner[1] . $inner[2] . ']';
}, 'a 12-foo b 34-bar c'), "\n";
for ($i = 0; $i < 2; $i++) {
    preg_match('/(?<year>\d{4})-(?<mon>\d\d)/', $i === 0 ? 'on 2024-05 ok' : 'on 1999-12 ok', $m);
    echo $m['year'], '/', $m['mon'], ' ', count($m), ' ';
    preg_match('#^/(?|a(*:1)|b(*:2))$#', $i === 0 ? '/b' : '/a', $mm);
    echo $mm['MARK'], "\n";
}
$hits = 0;
for ($round = 0; $round < 2; $round++) {
    for ($i = 0; $i < 5000; $i++) {
        $hits += preg_match('/k' . $i . 'x/', 'zk' . $i . 'xz');
    }
}
echo $hits, "\n";
$p = '/\s*,\s*/';
for ($i = 0; $i < 2; $i++) {
    echo implode('|', preg_split($p, 'a , b,c ,  d')), ' ', preg_replace($p, ';', 'x ,y'), ' ', preg_match_all($p, 'a,b,c'), "\n";
}
"##,
    );
    assert_eq!(
        out,
        "0110\n0110\n0110\na [foo:12|7zz] b [bar:34|7zz] c\n2024/05 5 2\n1999/12 5 1\n10000\na|b|c|d x;y 2\na|b|c|d x;y 2\n"
    );
}

/// Verifies `PREG_OFFSET_CAPTURE` turns every `$matches` entry into `[text, byte offset]`.
///
/// PHP's `PREG_OFFSET_CAPTURE` (bit 256) does not add a parallel array: it REPLACES each entry of
/// `$matches` with a two-element array whose key `0` is the captured text and whose key `1` is the
/// byte offset it starts at — `-1` for a capture that did not participate. Ignoring the flag was
/// SILENT: `preg_match()` still returned 1 and `$m[0]` still read back as the matched string, so
/// `$m[0][1]` yielded the string's second BYTE. Symfony's `Inline::parseScalar()` strips a trailing
/// `# comment` with `substr($output, 0, $match[0][1])`; that byte cast to 0 and truncated every
/// commented scalar to the empty string, so `autowire: true # ...` parsed as null.
///
/// The last case pins what must NOT change: without the flag a capture stays a bare string.
#[test]
fn test_preg_match_offset_capture_pairs_text_with_byte_offset() {
    let out = compile_and_run(
        r##"<?php
preg_match('/[ \t]+#/', 'true      # note', $m, PREG_OFFSET_CAPTURE);
echo var_export($m[0][0], true), '|', $m[0][1], '|', substr('true      # note', 0, $m[0][1]), "\n";

preg_match('/(a)?(b)/', 'zb', $m2, PREG_OFFSET_CAPTURE);
echo implode(',', array_keys($m2)), '|', $m2[0][0], $m2[0][1], '|[', $m2[1][0], ']', $m2[1][1],
    '|', $m2[2][0], $m2[2][1], '|', count($m2), "\n";

preg_match('/x(y)?z/', 'axz', $m3, PREG_OFFSET_CAPTURE);
echo implode(',', array_keys($m3)), '|', $m3[0][0], $m3[0][1], '|', count($m3), "\n";

preg_match('/(?P<k>\w+): (?P<v>\d+)/', 'aa: 12', $m4, PREG_OFFSET_CAPTURE);
echo implode(',', array_keys($m4)), '|', $m4['k'][0], $m4['k'][1], '|', $m4['v'][0], $m4['v'][1],
    '|', $m4[2][0], $m4[2][1], '|', count($m4), "\n";

echo preg_match('/nope/', 'abc', $m5, PREG_OFFSET_CAPTURE), '|', count($m5), "\n";

preg_match('/b/', 'aXbXb', $m6, PREG_OFFSET_CAPTURE, 3);
echo $m6[0][0], $m6[0][1], "\n";

preg_match('/(a)(b)/', 'ab', $m7);
echo $m7[0], $m7[1], $m7[2], '|', count($m7), "\n";
"##,
    );
    assert_eq!(
        out,
        "'      #'|4|true\n\
         0,1,2|b1|[]-1|b1|3\n\
         0|xz1|1\n\
         0,k,1,v,2|aa0|124|124|5\n\
         0|0\n\
         b4\n\
         abab|3\n"
    );
}

/// Verifies every PHP regex delimiter is honoured, not just `/`.
///
/// PHP accepts any non-alphanumeric, non-backslash, non-whitespace delimiter, and the bracket
/// forms close with their mate. Hardcoding `/` made every other delimiter fall through as an
/// UNDELIMITED pattern: PCRE2 then received the delimiters and modifiers as pattern bytes and
/// simply never matched — a silent zero, not an error. Symfony's Yaml component writes every
/// pattern as `#...#`, so its whole parser failed on `a: 1`.
#[test]
fn test_preg_match_honours_every_delimiter() {
    let out = compile_and_run(
        r#"<?php
foreach (['/^a: (\d+)$/', '#^a: (\d+)$#', '~^a: (\d+)$~', '{^a: (\d+)$}', '!^a: (\d+)$!',
          '%^a: (\d+)$%', '(^a: (\d+)$)', '[^a: (\d+)$]', '<^a: (\d+)$>'] as $pattern) {
    echo preg_match($pattern, 'a: 1', $m), ($m[1] ?? '-');
}
echo "|", preg_match('#^a: (\d+)$#u', 'a: 1', $u), ($u[1] ?? '-');
"#,
    );
    assert_eq!(out, "111111111111111111|11");
}

/// Verifies a pattern whose first byte is alphanumeric is refused as undelimited, as php does:
/// `preg_match('abc', 'abc')` warns "Delimiter must not be alphanumeric, backslash, or NUL byte"
/// and returns `false` instead of matching the bytes as a raw regex, `preg_last_error()` reports
/// `PREG_INTERNAL_ERROR`, and `preg_replace()` returns `null`. A runtime pattern takes the same
/// path as a literal one. Expected output is php 8.5.10's with the warnings silenced.
#[test]
fn test_preg_match_leaves_an_undelimited_pattern_alone() {
    let out = compile_and_run(
        r#"<?php
$runtime = $argc > 5 ? '/x/' : 'abc';
echo var_export(@preg_match('abc', 'abc'), true), "|", preg_last_error(), "|",
    var_export(@preg_match($runtime, 'abc'), true), "|",
    var_export(@preg_match('a/b/', 'a/b/'), true), "|",
    var_export(@preg_replace('abc', 'x', 'abc'), true), "|",
    preg_match('#a#', 'a');
"#,
    );
    assert_eq!(out, "false|1|false|false|NULL|1");
}

/// Verifies `preg_match("/hello/", "hello world")` returns 1 (match found).
#[test]
fn test_preg_match_simple() {
    let out = compile_and_run(r#"<?php echo preg_match("/hello/", "hello world");"#);
    assert_eq!(out, "1");
}

/// Verifies regex subjects beyond the fixed C-string scratch capacity remain intact.
#[test]
fn test_preg_match_accepts_subject_larger_than_cstr_scratch() {
    let out = compile_and_run(
        r#"<?php
$subject = str_repeat("a", 8192) . "z";
echo preg_match("/z$/", $subject) . ":" . preg_match_all("/a+/", $subject);
"#,
    );
    assert_eq!(out, "1:1");
}

/// Verifies regex string arguments accept gradual values while preserving every converted pair.
#[test]
fn test_regex_builtins_coerce_mixed_string_arguments() {
    let out = compile_and_run(
        r#"<?php
function regex_values(mixed $pattern, mixed $subject, ?int $limit): void {
    echo preg_match($pattern, $subject) . "|";
    echo preg_replace($pattern, "X", $subject, $limit) . "|";
    echo implode(",", preg_split($pattern, $subject, $limit));
}
regex_values("/[0-9]+/", "a1b22c", -1);
"#,
    );
    assert_eq!(out, "1|aXbXc|a,b,c");
}

/// Verifies literal `call_user_func()` dispatch to `preg_match()` includes regex runtime helpers.
#[test]
fn test_preg_match_call_user_func_literal() {
    let out = compile_and_run(r#"<?php echo call_user_func("preg_match", "/a/", "cat");"#);
    assert_eq!(out, "1");
}

/// Verifies first-class `preg_replace_callback()` references include regex runtime helpers.
#[test]
fn test_preg_replace_callback_first_class_callable_runtime() {
    let out = compile_and_run(
        r#"<?php
$cb = preg_replace_callback(...);
echo $cb("/[0-9]+/", function($m): string { return "X"; }, "a12b");
"#,
    );
    assert_eq!(out, "aXb");
}

/// Verifies first-class `preg_replace_callback()` still types callback matches as arrays.
#[test]
fn test_preg_replace_callback_first_class_callable_match_array_context() {
    let out = compile_and_run(
        r#"<?php
$cb = preg_replace_callback(...);
echo $cb("/a/", function($m): string { return strtoupper($m[0]); }, "cat");
"#,
    );
    assert_eq!(out, "cAt");
}

/// Verifies a `/u` pattern fails on a subject that is not valid UTF-8 the way php reports it:
/// `preg_match` answers false and `preg_replace` null, while valid subjects and patterns without
/// `u` keep their ordinary results.
#[test]
fn test_preg_utf8_modifier_fails_on_invalid_subject() {
    let out = compile_and_run(
        r#"<?php
$bin = $argc > 0 ? "ab\xff\xfecd" : 'x';
var_dump(preg_match('//u', $bin));
var_dump(preg_replace('/[\p{Cc}\x7F]++/u', '', $bin));
var_dump(preg_replace('/b/u', 'B', 'abc'), preg_match('/b/u', 'abc'));
echo strlen(preg_replace('/b/', 'B', $bin)), "\n";
"#,
    );
    assert_eq!(out, "bool(false)\nNULL\nstring(3) \"aBc\"\nint(1)\n6\n");
}

/// Verifies `preg_match("/xyz/", "hello world")` returns 0 (no match).
#[test]
fn test_preg_match_no_match() {
    let out = compile_and_run(r#"<?php echo preg_match("/xyz/", "hello world");"#);
    assert_eq!(out, "0");
}

/// Verifies `preg_match` with the `i` modifier performs case-insensitive matching.
#[test]
fn test_preg_match_case_insensitive() {
    let out = compile_and_run(r#"<?php echo preg_match("/HELLO/i", "hello world");"#);
    assert_eq!(out, "1");
}

/// Verifies `preg_match("/[0-9]+/", "abc123def")` finds a digit sequence in the subject.
#[test]
fn test_preg_match_pattern() {
    let out = compile_and_run(r#"<?php echo preg_match("/[0-9]+/", "abc123def");"#);
    assert_eq!(out, "1");
}

/// Exposes representative locale, signal, regex, grapheme, and fileinfo constants.
#[test]
fn test_standard_extension_integer_constants() {
    let out = compile_and_run(
        r#"<?php
echo LC_CTYPE . '|';
echo SIG_DFL . ',' . SIGINT . ',' . SIGQUIT . ',' . SIGALRM . ',' . SIGTERM . ',' . SIGUSR1 . ',' . SIGUSR2 . '|';
echo PCRE_VERSION_MAJOR . '.' . PCRE_VERSION_MINOR . ',' . GRAPHEME_EXTR_MAXBYTES . ',' . FILEINFO_MIME_TYPE;
"#,
    );
    let locale_category = if cfg!(target_os = "macos") { 2 } else { 0 };
    let user_signal = if cfg!(target_os = "macos") { 30 } else { 10 };
    let user_signal_two = if cfg!(target_os = "macos") { 31 } else { 12 };
    assert_eq!(
        out,
        format!(
            "{locale_category}|0,2,3,14,15,{user_signal},{user_signal_two}|10.47,1,16"
        )
    );
}

/// Verifies PCRE positive lookahead works through the PCRE2-backed regex runtime.
#[test]
fn test_preg_match_pcre_positive_lookahead() {
    let out = compile_and_run(r#"<?php echo preg_match("/foo(?=bar)/", "foobar");"#);
    assert_eq!(out, "1");
}

/// Verifies PCRE positive lookbehind works through the PCRE2-backed regex runtime.
#[test]
fn test_preg_match_pcre_positive_lookbehind() {
    let out = compile_and_run(r#"<?php echo preg_match("/(?<=foo)bar/", "foobar");"#);
    assert_eq!(out, "1");
}

/// Verifies `preg_match()` writes the full match and capture groups into `$matches`.
#[test]
fn test_preg_match_populates_matches_array() {
    let out = compile_and_run(
        r#"<?php
$ok = preg_match("/(a)(b)/", "zab", $matches);
echo $ok . "|" . count($matches) . "|" . $matches[0] . "," . $matches[1] . "," . $matches[2];
"#,
    );
    assert_eq!(out, "1|3|ab,a,b");
}

/// Verifies `preg_match()` honors positive and negative starting offsets without rebasing anchors.
#[test]
fn test_preg_match_capture_starting_offset() {
    let out = compile_and_run(
        r#"<?php
$first = preg_match('/a/', 'ab', $firstMatches, 0, 1);
$second = preg_match('/b/', 'ab', $secondMatches, 0, -1);
$anchored = preg_match('/^b/', 'ab', $anchoredMatches, 0, 1);
echo $first . ':' . count($firstMatches) . '|';
echo $second . ':' . $secondMatches[0] . '|';
echo $anchored . ':' . count($anchoredMatches);
"#,
    );
    assert_eq!(out, "0:0|1:b|0:0");
}

/// Verifies the `A` modifier anchors matching at the requested byte offset.
#[test]
fn test_preg_match_anchored_modifier() {
    let out = compile_and_run(
        r#"<?php
$lineEnd = preg_match('/[ \t]*+(?:#.*)?$/Am', "dev\n", $lineMatches, 0, 0);
$atOffset = preg_match('/foo/A', 'xxfoo', $offsetMatches, 0, 2);
$fromStart = preg_match('/foo/A', 'xxfoo', $startMatches, 0, 0);
echo $lineEnd . ':' . count($lineMatches) . '|';
echo $atOffset . ':' . $offsetMatches[0] . '|';
echo $fromStart . ':' . count($startMatches);
"#,
    );
    assert_eq!(out, "0:0|1:foo|0:0");
}

/// Verifies a nullable by-reference parameter receives the capture array through its ref-cell.
#[test]
fn test_preg_match_capture_writes_through_nullable_ref_parameter() {
    let out = compile_and_run(
        r#"<?php
function wrapped(string $pattern, string $subject, ?array &$matches = null, int $flags = 0, int $offset = 0): int {
    return preg_match($pattern, $subject, $matches, $flags, $offset);
}
$matches = null;
$ok = wrapped('/(a)(b)/', 'zab', $matches);
echo $ok . '|' . count($matches) . '|' . $matches[0] . ',' . $matches[1] . ',' . $matches[2];
"#,
    );
    assert_eq!(out, "1|3|ab,a,b");
}

/// Verifies `preg_match()` sizes `$matches` from the compiled capture count, not a fixed window.
#[test]
fn test_preg_match_populates_matches_beyond_ninety_nine() {
    let out = compile_and_run(
        r#"<?php
$pattern = "/";
$subject = "";
$i = 0;
while ($i < 105) {
    $pattern = $pattern . "(a)";
    $subject = $subject . "a";
    $i = $i + 1;
}
$pattern = $pattern . "/";
preg_match($pattern, $subject, $matches);
echo count($matches) . "|" . $matches[100] . $matches[105];
"#,
    );
    assert_eq!(out, "106|aa");
}

/// Verifies `preg_match()` replaces an existing matches variable with an empty array on no-match.
#[test]
fn test_preg_match_no_match_clears_matches_array() {
    let out = compile_and_run(
        r#"<?php
$matches = ["old"];
$ok = preg_match("/x/", "abc", $matches);
echo $ok . "|" . count($matches);
"#,
    );
    assert_eq!(out, "0|0");
}

/// Verifies `preg_match()` returns PHP `false` for the removed `/e` modifier and for an
/// invalid pattern, with and without a capture destination, and that a real match still fills `$matches`.
///
/// PHP leaves a supplied destination unchanged on those failures. The ARM64 capture helper
/// must reject `/e` before compilation; the same sentinel keeps x86_64 behavior aligned.
#[test]
fn test_preg_match_e_modifier_preserves_capture_destination() {
    let out = compile_and_run(
        r#"<?php
$matches = ["stale"];
$result = @preg_match("/a/e", "a", $matches);
var_dump($result, $matches);
$none = @preg_match("/a/e", "a");
var_dump($none);
$bad = ["stale"];
$invalid = @preg_match("/[/", "a", $bad);
var_dump($invalid, $bad);
$ok = [];
$hit = preg_match("/(a)/", "a", $ok);
var_dump($hit, $ok);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\narray(1) {\n  [0]=>\n  string(5) \"stale\"\n}\nbool(false)\nbool(false)\narray(1) {\n  [0]=>\n  string(5) \"stale\"\n}\nint(1)\narray(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"a\"\n}\n"
    );
}

/// Verifies unmatched optional captures before later captures materialize as empty strings.
#[test]
fn test_preg_match_unmatched_interior_capture_is_empty() {
    let out = compile_and_run(
        r#"<?php
preg_match("/(a)?(b)/", "b", $matches);
echo count($matches) . "|" . $matches[0] . "|" . $matches[1] . "|" . $matches[2];
"#,
    );
    assert_eq!(out, "3|b||b");
}

/// Verifies named arguments can provide the optional by-reference `$matches` output variable.
#[test]
fn test_preg_match_named_matches_argument() {
    let out = compile_and_run(
        r#"<?php
preg_match(pattern: "/([0-9]+)/", subject: "id=42", matches: $matches);
echo $matches[1];
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies a `$matches` variable created by `preg_match()` is visible after an `if` condition.
#[test]
fn test_preg_match_matches_array_visible_after_condition() {
    let out = compile_and_run(
        r#"<?php
if (preg_match("/([A-Z]+)/", "abcXYZ", $matches)) {
    echo $matches[1];
}
"#,
    );
    assert_eq!(out, "XYZ");
}

/// Verifies `preg_match("/[0-9]+/", "abcdef")` returns 0 when no digits are present.
#[test]
fn test_preg_match_no_digits() {
    let out = compile_and_run(r#"<?php echo preg_match("/[0-9]+/", "abcdef");"#);
    assert_eq!(out, "0");
}

/// Verifies `preg_match` with the Unicode property escape `\p{L}+` matches a run of letters
/// including non-ASCII characters (Japanese kana).
#[test]
fn test_preg_match_unicode_property_letter() {
    let out = compile_and_run(r#"<?php echo preg_match("/\p{L}+/u", "日本語123");"#);
    assert_eq!(out, "1");
}

/// Verifies `preg_match` with `\p{L}+` at the start and end anchors rejects a string that
/// contains digits after the letter run ("日本語123").
#[test]
fn test_preg_match_unicode_property_letter_rejects_digit_suffix() {
    let out = compile_and_run(r#"<?php echo preg_match("/^\p{L}+$/u", "日本語123");"#);
    assert_eq!(out, "0");
}

/// Verifies `\p{Lu}` (uppercase letter) followed by `\p{Ll}+` (lowercase letter run) matches
/// a capitalized word like "Hello" via the case-insensitive modifier aliases.
#[test]
fn test_preg_match_unicode_property_case_aliases() {
    let out = compile_and_run(r#"<?php echo preg_match("/^\p{Lu}\p{Ll}+$/u", "Hello");"#);
    assert_eq!(out, "1");
}

/// Verifies `\P{N}+` (negated numeric property) matches a run of non-digit characters like "abc".
#[test]
fn test_preg_match_negated_unicode_property() {
    let out = compile_and_run(r#"<?php echo preg_match("/^\P{N}+$/u", "abc");"#);
    assert_eq!(out, "1");
}

/// Verifies `preg_match_all` returns the count of non-overlapping matches (3 digits in "a1b2c3").
#[test]
fn test_preg_match_all_count() {
    let out = compile_and_run(r#"<?php echo preg_match_all("/[0-9]+/", "a1b2c3");"#);
    assert_eq!(out, "3");
}

/// Verifies `preg_match_all()` writes its pattern-order full-match list by reference.
#[test]
fn test_preg_match_all_with_capture_destination() {
    let out = compile_and_run(
        r#"<?php
$count = preg_match_all('/[0-9]+/', 'a1b22c333', $matches, PREG_PATTERN_ORDER);
echo $count . ':' . count($matches) . ':' . implode(',', $matches[0]);
"#,
    );
    assert_eq!(out, "3:1:1,22,333");
}

/// The `$matches` dumper every `preg_match_all()` shape test shares.
///
/// It prints keys as well as values, so a hash read back as a renumbered list — the exact way a
/// wrong storage tag fails — changes the expected string instead of passing silently. Every
/// expectation below is the measured `php -n` 8.5 output for the same fixture.
const PREG_MATCHES_DUMPER: &str = r#"
function dumpv($v) {
    if (is_array($v)) {
        $parts = [];
        foreach ($v as $k => $item) {
            $parts[] = $k . '=' . dumpv($item);
        }
        return '[' . implode(',', $parts) . ']';
    }
    return (string)$v;
}
"#;

/// Verifies pattern-order `$matches` carries one column per compiled group, named or not.
///
/// PHP emits a column for EVERY capture group — including one that never participates, whose
/// column is filled with empty strings — and writes a declared name immediately before the
/// numeric key it doubles. The previous runtime built only column zero.
#[test]
fn test_preg_match_all_pattern_order_emits_every_capture_group() {
    let out = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/(a)(b)?(?<z>c)?/', 'ab ac a', $m);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(
        out,
        "3:[0=[0=ab,1=ac,2=a],1=[0=a,1=a,2=a],2=[0=b,1=,2=],z=[0=,1=c,2=],3=[0=,1=c,2=]]"
    );
}

/// Verifies `PREG_SET_ORDER` builds one row per match, trimmed after its last live group.
#[test]
fn test_preg_match_all_set_order_builds_one_trimmed_row_per_match() {
    let out = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/(a)(b)?(?<z>c)?/', 'ab ac a', $m, PREG_SET_ORDER);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(out, "3:[0=[0=ab,1=a,2=b],1=[0=ac,1=a,2=,z=c,3=c],2=[0=a,1=a]]");
}

/// Verifies numbered groups reach both orders when the pattern declares no name at all.
#[test]
fn test_preg_match_all_numbered_groups_reach_both_orders() {
    let pattern_order = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/([0-9]+)([a-z])/', 'a1b22c333d', $m);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(
        pattern_order,
        "3:[0=[0=1b,1=22c,2=333d],1=[0=1,1=22,2=333],2=[0=b,1=c,2=d]]"
    );

    let set_order = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/([0-9]+)([a-z])/', 'a1b22c333d', $m, PREG_SET_ORDER);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(
        set_order,
        "3:[0=[0=1b,1=1,2=b],1=[0=22c,1=22,2=c],2=[0=333d,1=333,2=d]]"
    );
}

/// Verifies the no-match shapes: pattern order still emits every (empty) column, set order not.
#[test]
fn test_preg_match_all_no_match_shapes_differ_by_order() {
    let pattern_order = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/(a)(b)?/', 'zzz', $m);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(pattern_order, "0:[0=[],1=[],2=[]]");

    let set_order = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/(a)(b)?/', 'zzz', $m, PREG_SET_ORDER);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(set_order, "0:[]");
}

/// Verifies a zero-length match still advances the cursor and produces one row per position.
///
/// The position ONE PAST the last byte is a legal search start, and PHP reports a zero-length
/// match there, so `/x*/` over `axb` matches four times, not three. Both the counting helper and
/// the capture helper used to stop at the null terminator and lose that last match.
#[test]
fn test_preg_match_all_zero_length_matches_advance() {
    let out = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$n = preg_match_all('/x*/', 'axb', $m, PREG_SET_ORDER);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(out, "4:[0=[0=],1=[0=x],2=[0=],3=[0=]]");

    // The count-only helper takes a different path and had the same off-by-one.
    let counted = compile_and_run(r#"<?php echo preg_match_all('/x*/', 'axb');"#);
    assert_eq!(counted, "4");
}

/// Verifies Symfony's `HeaderUtils::split()` call, the shape that first exposed the gap.
///
/// It is the hard case in one fixture: a RUNTIME-BUILT pattern (so nothing static can classify
/// it), the `/x` extended flag, a named group, and `PREG_SET_ORDER`. Reading only column zero
/// collapsed all three parts into one row, which is how a `Cache-Control: no-cache, private`
/// response header came back as `, private`.
#[test]
fn test_preg_match_all_set_order_splits_a_header_the_symfony_way() {
    let out = compile_and_run(&format!(
        r#"<?php{PREG_MATCHES_DUMPER}
$separators = ',';
$quotedSeparators = preg_quote($separators, '/');
$n = preg_match_all('
    /
        (?!\s)
            (?:
                # quoted-string
                "(?:[^"\\\\]|\\\\.)*(?:"|\\\\|$)
            |
                # token
                [^"'.$quotedSeparators.']+
            )+
        (?<!\s)
    |
        # separator
        \s*
        (?<separator>['.$quotedSeparators.'])
        \s*
    /x', trim('no-cache, private'), $m, PREG_SET_ORDER);
echo $n, ':', dumpv($m);
"#
    ));
    assert_eq!(out, "3:[0=[0=no-cache],1=[0=, ,separator=,,1=,],2=[0=private]]");
}

/// Verifies `preg_match_all` returns 0 when the pattern has no matches in the subject.
#[test]
fn test_preg_match_all_no_matches() {
    let out = compile_and_run(r#"<?php echo preg_match_all("/[0-9]+/", "abcdef");"#);
    assert_eq!(out, "0");
}

/// Verifies `preg_match_all` fills `$matches` in default PATTERN_ORDER with numbered groups.
#[test]
fn test_preg_match_all_populates_pattern_order_matches() {
    let out = compile_and_run(
        r#"<?php
$count = preg_match_all("/([a-z]+)([0-9]+)/", "a1 b22", $all);
echo $count . ":" . count($all) . ":" . $all[0][1] . ":" . $all[1][0] . ":" . $all[2][1];
"#,
    );
    assert_eq!(out, "2:3:b22:a:22");
}

/// Verifies Termwind-style newline counting through `$matches[0]`.
#[test]
fn test_preg_match_all_termwind_newline_matches() {
    let out = compile_and_run(
        r#"<?php
$content = "one\n\ntwo\nthree";
preg_match_all("/\n+/", $content, $matches);
echo count($matches[0]) . ":" . strlen($matches[0][0]);
"#,
    );
    assert_eq!(out, "2:2");
}

/// Verifies Termwind-style `PREG_OFFSET_CAPTURE` cells as `[string, offset]`.
#[test]
fn test_preg_match_all_offset_capture() {
    let out = compile_and_run(
        r#"<?php
preg_match_all("/([a-z]+)([0-9]+)/", "a1 b22", $offsetAll, PREG_OFFSET_CAPTURE);
echo $offsetAll[0][1][0] . ":" . $offsetAll[0][1][1] . ":" . $offsetAll[1][0][1] . ":" . $offsetAll[2][1][1];
"#,
    );
    assert_eq!(out, "b22:3:0:4");
}

/// Verifies a Termwind-like styling walk over `$matches[0]` offset-capture rows.
#[test]
fn test_preg_match_all_termwind_styling_offset_capture() {
    let out = compile_and_run(
        r#"<?php
$text = "ab<c>de";
preg_match_all("/<[^>]+>|[^<]+/", $text, $matches, PREG_OFFSET_CAPTURE);
$i = 0;
while ($i < count($matches[0])) {
    echo $matches[0][$i][0] . "@" . $matches[0][$i][1] . "|";
    $i = $i + 1;
}
"#,
    );
    assert_eq!(out, "ab@0|<c>@2|de@5|");
}

/// Verifies `PREG_SET_ORDER` fills `$matches[match][group]`.
#[test]
fn test_preg_match_all_set_order() {
    let out = compile_and_run(
        r#"<?php
$count = preg_match_all("/([a-z]+)([0-9]+)/", "a1 b22", $set, PREG_SET_ORDER);
echo $count . ":" . count($set) . ":" . $set[0][0] . ":" . $set[0][1] . ":" . $set[1][2];
"#,
    );
    assert_eq!(out, "2:2:a1:a:22");
}

/// Verifies `PREG_UNMATCHED_AS_NULL` and zero-match PATTERN_ORDER row counts.
#[test]
fn test_preg_match_all_unmatched_null_and_empty_rows() {
    let out = compile_and_run(
        r#"<?php
preg_match_all("/(a)?(b)(c)?/", "b", $nullAll, PREG_UNMATCHED_AS_NULL);
echo ($nullAll[1][0] === null ? "n" : "bad") . ":" . $nullAll[2][0] . ":" . ($nullAll[3][0] === null ? "n" : "bad") . ":";
preg_match_all("/(x)(y)/", "abc", $none);
echo count($none) . ":" . count($none[0]) . ":" . count($none[1]) . ":" . count($none[2]);
"#,
    );
    assert_eq!(out, "n:b:n:3:0:0:0");
}

/// Verifies named `matches` / `flags` arguments populate the capture matrix.
#[test]
fn test_preg_match_all_named_matches_and_flags() {
    let out = compile_and_run(
        r#"<?php
$count = preg_match_all(pattern: "/([a-z])([0-9])/", subject: "a1 b2", matches: $all, flags: PREG_SET_ORDER);
echo $count . ":" . $all[1][0] . ":" . $all[1][2];
"#,
    );
    assert_eq!(out, "2:b2:2");
}

/// Verifies an invalid pattern returns PHP false and leaves the caller's matches array untouched.
#[test]
fn test_preg_match_all_invalid_pattern_keeps_matches() {
    let out = compile_and_run(
        r#"<?php
$matches = ["stale"];
echo preg_match_all("/(/", "subject", $matches) . ":" . count($matches);
"#,
    );
    assert_eq!(out, ":1");
}

/// Verifies every shim-backed regex family handles an invalid pattern without exposing a
/// partial handle, invoking callbacks, or returning partially initialized capture data.
///
/// `preg_match()` returns PHP `false` and leaves the supplied `$matches` array in place.
/// `preg_replace_callback()` returns real PHP null. Concatenation renders that null
/// as empty, and `??` selects the default, so the callback sections are `:0` and `null:0`.
#[test]
fn test_regex_families_reject_invalid_patterns_safely() {
    let out = compile_and_run(
        r#"<?php
$matches = ["stale"];
$callbackCalls = 0;
echo (int)mb_ereg_match("(", "subject") . "|";
echo preg_match("/(/", "subject", $matches) . ":" . count($matches) . "|";
echo preg_match_all("/(/", "subject") . "|";
echo preg_replace("/(/", "x", "subject") . "|";
echo preg_replace_callback("/(/", function($m) use (&$callbackCalls): string {
    $callbackCalls = $callbackCalls + 1;
    return "called";
}, "subject") . ":" . $callbackCalls . "|";
echo preg_replace_callback("/x/e", function($m) use (&$callbackCalls): string {
    $callbackCalls = $callbackCalls + 1;
    return "called";
}, "x") ?? "null", ":", $callbackCalls, "|";
var_dump(preg_split("/(/", "subject"));
"#,
    );
    assert_eq!(out, "0|:1|||:0|null:0|bool(false)\n");
}

/// Verifies `preg_replace_callback()` returns real PHP null for an invalid pattern and `/e`.
///
/// The null is distinct from a string: `is_string` is false, `=== null` and `is_null`
/// are true, and `gettype` reports `NULL`. A valid empty subject stays an empty string,
/// and a normal replacement still runs. Direct calls and the first-class callable share
/// that result.
#[test]
fn test_preg_replace_callback_invalid_pattern_returns_real_null() {
    let out = compile_and_run(
        r#"<?php
$calls = 0;
$callback = function (array $matches) use (&$calls): string {
    $calls = $calls + 1;
    return "x";
};
$invalid = @preg_replace_callback("/[/", $callback, "a");
var_dump($invalid, is_string($invalid), $invalid === null, is_null($invalid), gettype($invalid));
echo $calls, "|";
$calls = 0;
$eval = @preg_replace_callback("/a/e", $callback, "a");
var_dump($eval, is_string($eval), $eval === null, is_null($eval), gettype($eval));
echo $calls, "|";
$empty = preg_replace_callback("/x/", $callback, "");
echo ($empty === "" ? "empty" : "other"), (is_string($empty) ? "s" : "n"), strlen($empty), "|";
echo preg_replace_callback("/a/", $callback, "a"), "|";
$cb = preg_replace_callback(...);
$through = @$cb("/[/", $callback, "a");
echo (is_null($through) ? "null" : "bad"), (is_string($through) ? "s" : "n"), ($through === null ? "eq" : "ne");
"#,
    );
    assert_eq!(
        out,
        "NULL\nbool(false)\nbool(true)\nbool(true)\nstring(4) \"NULL\"\n0|NULL\nbool(false)\nbool(true)\nbool(true)\nstring(4) \"NULL\"\n0|emptys0|x|nullneq"
    );
}

/// Verifies a declared string return can return `preg_replace_callback()` directly.
///
/// The static type is `mixed`, matching `preg_replace()`. A `string|null` return
/// would reject this program, which compiled before the null result was modeled.
#[test]
fn test_preg_replace_callback_string_function_returns_replacement() {
    let out = compile_and_run(
        r#"<?php
function clean(string $s): string {
    return preg_replace_callback('/a/', fn($m) => strtoupper($m[0]), $s);
}
echo clean("banana");
"#,
    );
    assert_eq!(out, "bAnAnA");
}

/// Verifies every invalid pattern returns PHP null, and an unmapped valid modifier does not.
///
/// `/a/z` is an unknown modifier, `"/abc"` has no ending delimiter, and `/a/e`
/// is the removed eval modifier. elephc does not emit PHP's preg warning text.
/// `/a b/x` is extended mode: the pattern is `ab`, so subject `"a b"` is unchanged
/// and subject `"ab"` is replaced. A space inside a character class still matches.
#[test]
fn test_preg_replace_callback_invalid_patterns_return_null() {
    let out = compile_and_run(
        r#"<?php
$calls = 0;
$callback = function (array $matches) use (&$calls): string {
    $calls = $calls + 1;
    return "X";
};
$unknown = @preg_replace_callback("/a/z", $callback, "a");
$missing = @preg_replace_callback("/abc", $callback, "abc");
$eval = @preg_replace_callback("/a/e", $callback, "a");
$bare_e = @preg_replace_callback("/abce", $callback, "a");
$spaced = preg_replace_callback("/a b/x", $callback, "a b");
$compact = preg_replace_callback("/a b/x", $callback, "ab");
$class = preg_replace_callback("/[a b]/x", $callback, " ");
echo (is_null($unknown) ? "n" : "s"), (is_string($unknown) ? "s" : "n"), "|";
echo (is_null($missing) ? "n" : "s"), (is_string($missing) ? "s" : "n"), "|";
echo (is_null($eval) ? "n" : "s"), (is_null($bare_e) ? "n" : "s"), "|";
echo $spaced, "|", $compact, "|", $class, "|", $calls;
"#,
    );
    assert_eq!(out, "nn|nn|nn|a b|X|X|2");
}

/// Verifies space, LF, and CR in the modifier suffix are ignored, matching PHP.
///
/// A tab is not one of those bytes, so PHP treats it as an unknown modifier and
/// the call returns null. The callback still runs for the ignored whitespace.
#[test]
fn test_preg_replace_callback_modifier_whitespace_is_ignored() {
    let out = compile_and_run(
        r#"<?php
$calls = 0;
$callback = function (array $matches) use (&$calls): string {
    $calls = $calls + 1;
    return "X";
};
$nl = preg_replace_callback("/a/\n", $callback, "a");
$sp = preg_replace_callback("/a/ i", $callback, "A");
$cr = preg_replace_callback("/a/\r", $callback, "a");
$tab = @preg_replace_callback("/a/\t", $callback, "a");
echo $nl, "|", $sp, "|", $cr, "|";
echo (is_null($tab) ? "n" : "s"), "|", $calls;
"#,
    );
    assert_eq!(out, "X|X|X|n|3");
}

/// Verifies `/x` keeps leading PCRE2 verbs at the start of the pattern.
///
/// `(*UTF)`, `(*ANYCRLF)`, and similar directives are valid only before any other
/// pattern item. Prefixing `(?x)` makes `preg_match` return false and the replace
/// calls return null. PHP 8.2–8.5 returns a match and the replacement.
#[test]
fn test_preg_extended_leading_verbs_stay_at_pattern_start() {
    let out = compile_and_run(
        r#"<?php
echo preg_match("/(*UTF)a/x", "a"), "|";
echo preg_replace("/(*ANYCRLF)a/x", "Y", "ab"), "|";
echo preg_replace_callback("/(*UTF)a/x", function ($m) { return "X"; }, "ab");
"#,
    );
    assert_eq!(out, "1|Yb|Xb");
}

/// Verifies a small callback replacement allocates its output block with the
/// right size on x86_64 and that an empty subject returns an empty string.
#[test]
fn test_preg_replace_callback_small_output_and_empty_subject() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace_callback('/[a-z]/', function ($m) { return strtoupper($m[0]); }, 'ab'), '|';
echo preg_replace_callback('/x/', function ($m) { return 'y'; }, ''), '|';
"#,
    );
    assert_eq!(out, "AB||");
}

/// Verifies `preg_replace` substitutes the first matching occurrence of a literal pattern.
#[test]
fn test_preg_replace_simple() {
    let out = compile_and_run(r#"<?php echo preg_replace("/world/", "PHP", "hello world");"#);
    assert_eq!(out, "hello PHP");
}

/// Verifies weak builtin string binding invokes `__toString()` before regex replacement.
#[test]
fn test_preg_replace_accepts_stringable_subject() {
    let out = compile_and_run(
        r#"<?php
class RegexSubject implements Stringable {
    public function __toString(): string { return 'abc'; }
}
echo preg_replace('/b/', 'B', new RegexSubject());
"#,
    );
    assert_eq!(out, "aBc");
}

/// Verifies `preg_replace` substitutes all non-overlapping matches of a digit pattern.
#[test]
fn test_preg_replace_pattern() {
    let out = compile_and_run(r#"<?php echo preg_replace("/[0-9]+/", "X", "a1b2c3");"#);
    assert_eq!(out, "aXbXcX");
}

/// Verifies the array-pattern form applies each pattern in order and selects array replacements
/// by position, using an empty string when the replacement array is shorter.
#[test]
fn test_preg_replace_array_patterns() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace(['/a/', '/b/'], 'x', 'aba'), '|';
echo preg_replace(['/a/', '/b/'], ['x', 'y'], 'aba'), '|';
echo preg_replace(['/a/', '/b/'], ['x'], 'aba');
"#,
    );
    assert_eq!(out, "xxx|xyx|xx");
}

/// Verifies the optional limit stops replacement after the requested number of matches.
#[test]
fn test_preg_replace_limit() {
    let out = compile_and_run(r#"<?php echo preg_replace("/a/", "x", "aaaa", 2);"#);
    assert_eq!(out, "xxaa");
}

/// Verifies an undefined by-reference counter receives the completed replacement count.
#[test]
fn test_preg_replace_initializes_count_output() {
    let out = compile_and_run(
        r#"<?php
$result = preg_replace("/a/", "x", "aaaa", 2, $count);
echo $result . "|" . $count;
"#,
    );
    assert_eq!(out, "xxaa|2");
}

/// Verifies named arguments retain source evaluation order and bind the counter destination.
#[test]
fn test_preg_replace_named_count_output() {
    let out = compile_and_run(
        r#"<?php
$count = 99;
$result = preg_replace(subject: "aaa", count: $count, replacement: "x", pattern: "/a/");
echo $result . "|" . $count;
"#,
    );
    assert_eq!(out, "xxx|3");
}

/// Verifies PCRE lazy quantifiers keep their non-greedy behavior through PCRE2.
#[test]
fn test_preg_replace_pcre_lazy_quantifier() {
    let out = compile_and_run(r#"<?php echo preg_replace("/a+?/", "X", "aaa");"#);
    assert_eq!(out, "XXX");
}

/// Verifies `preg_replace` with Unicode property escape `\p{N}+` replaces all digit runs in a string.
#[test]
fn test_preg_replace_unicode_property_number() {
    let out = compile_and_run(r#"<?php echo preg_replace("/\p{N}+/u", "X", "abc123def456");"#);
    assert_eq!(out, "abcXdefX");
}

/// Verifies an invalid pattern and the removed `/e` modifier produce PHP null,
/// including null identity and string predicates, instead of leaking the input or
/// replacement string through the failure path.
#[test]
fn test_preg_replace_invalid_pattern_and_e_modifier_return_null() {
    let out = compile_and_run(
        r#"<?php
$bad = @preg_replace("/[/", "x", "abc");
var_dump($bad, $bad === null, is_string($bad));
$eval = @preg_replace("/a/e", "phpversion()", "a");
var_dump($eval, $eval === null);
"#,
    );
    assert_eq!(out, "NULL\nbool(true)\nbool(false)\nNULL\nbool(true)\n");
}

/// Verifies `preg_match`, `preg_match_all`, and `preg_split` return PHP false for an
/// invalid pattern and for the removed `/e` modifier, while a valid pattern with no
/// match still returns integer zero or a real empty result array.
#[test]
fn test_regex_failure_paths_return_false() {
    let out = compile_and_run(
        r#"<?php
var_dump(preg_match("/[/", "a"));
var_dump(preg_match("/a/e", "a"));
var_dump(preg_match("/z/", "a"));
var_dump(preg_match_all("/[/", "a"));
var_dump(preg_split("/a/e", "a"));
var_dump(preg_split("/a/", "a") === false);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nint(0)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}

/// Verifies `preg_replace` returns the subject unchanged when the pattern has no matches.
#[test]
fn test_preg_replace_no_match() {
    let out = compile_and_run(
        r#"<?php
$count = 99;
echo preg_replace("/xyz/", "ABC", "hello world", -1, $count) . "|" . $count;
"#,
    );
    assert_eq!(out, "hello world|0");
}

/// Verifies `preg_replace` expands the braced `${n}` and `${nn}` backreferences PHP accepts,
/// keeping a digit after the brace literal and leaving malformed braced forms untouched.
#[test]
fn test_preg_replace_braced_backreferences() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace('/(a)(b)/', '${2}${1}', 'xaby'), '|';
echo preg_replace('/(a)/', '${1}0', 'a'), '|';
echo preg_replace('/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)/', '[${10}]', 'abcdefghij'), '|';
echo preg_replace('/(a)/', '${x}', 'a'), '|';
echo preg_replace('/(a)/', '${1', 'a'), '|';
echo preg_replace('/(a)/', '${123}', 'a'), '|';
echo preg_replace('/(a)/', '$1${1}\1', 'a');
"#,
    );
    assert_eq!(out, "xbay|a0|[j]|${x}|${1|${123}|aaa");
}

/// Verifies `preg_replace_callback` invokes the closure for each match and the callback return
/// value replaces the matched text; captures are accessible via `$matches[0]`.
#[test]
fn test_preg_replace_callback_matches_array() {
    let out = compile_and_run(
        r#"<?php
$result = preg_replace_callback(
    "/(\d+)/",
    function($matches) {
        return "[" . $matches[0] . "]";
    },
    "price: 123 and 456"
);
echo $result;
"#,
    );
    assert_eq!(out, "price: [123] and [456]");
}

/// Verifies the callback's `$matches` is php's row: named groups before their numbers, the
/// interior unmatched group as "", a trailing `MARK`, and a retained row keeps its keys.
#[test]
fn test_preg_replace_callback_named_groups_and_mark_row() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace_callback('~(?<word>[a-z]+)(*:77)~', function (array $row): string {
    return json_encode($row);
}, 'one'), "\n";
echo preg_replace_callback('~(?<w>[a-z])(\d)?(x)~', fn(array $m): string => json_encode($m), 'ax b1x'), "\n";
echo preg_replace_callback('~([a-z])(\d)?~', fn(array $m): string => json_encode($m), 'a b1'), "\n";
$kept = [];
echo preg_replace_callback('~(?<k>\w)=(?<v>\d+)~', function (array $m) use (&$kept): string {
    $kept[] = $m;
    return $m['k'] . ':' . $m['v'] . '/' . $m[2];
}, 'a=1,b=22', -1, $count), "|$count\n";
echo json_encode($kept), "\n";
try {
    preg_replace_callback('~(?<n>x)~', function (array $m): string { throw new Exception($m['n']); }, 'xx');
} catch (Exception $e) { echo get_class($e), ":", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        concat!(
            "{\"0\":\"one\",\"word\":\"one\",\"1\":\"one\",\"MARK\":\"77\"}\n",
            "{\"0\":\"ax\",\"w\":\"a\",\"1\":\"a\",\"2\":\"\",\"3\":\"x\"} {\"0\":\"b1x\",\"w\":\"b\",\"1\":\"b\",\"2\":\"1\",\"3\":\"x\"}\n",
            "[\"a\",\"a\"] [\"b1\",\"b\",\"1\"]\n",
            "a:1/1,b:22/22|2\n",
            "[{\"0\":\"a=1\",\"k\":\"a\",\"1\":\"a\",\"v\":\"1\",\"2\":\"1\"},{\"0\":\"b=22\",\"k\":\"b\",\"1\":\"b\",\"v\":\"22\",\"2\":\"22\"}]\n",
            "Exception:x\n",
        )
    );
}

/// Verifies a nested regex in the callback cannot free the outer replacement subject.
///
/// Heap debugging poisons released blocks, so the output assertion also catches a
/// cursor that resumes inside the shared `__rt_cstr2` storage after a nested grow.
#[test]
fn test_preg_replace_callback_nested_regex_keeps_outer_subject_alive() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$longer = str_repeat("c", 20000);
$subject = str_repeat("a", 5000) . "X" . str_repeat("b", 5000);
$result = preg_replace_callback(
    "/X/",
    function ($matches) use ($longer) {
        preg_match("/c/", $longer);
        return "Y";
    },
    $subject
);
echo strlen($result), "|", str_contains($result, "aYb") ? "match" : "bad", "|", str_ends_with($result, "bbb") ? "tail" : "bad";
"#,
    );
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "10001|match|tail", "{}", output.stderr);
}

/// Verifies a grown callback replacement survives assignment instead of aliasing freed storage.
#[test]
fn test_preg_replace_callback_grown_result_survives_assignment() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$subject = str_repeat("a", 5000) . "X";
$out = preg_replace_callback('/X/', function ($m) { return str_repeat("b", 10000); }, $subject);
echo strlen($out), "|", str_contains($out, "bbbb") ? "ok" : "bad", "\n";
"#,
    );
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "15000|ok\n", "{}", output.stderr);
}

/// Verifies `preg_replace_callback` returns a valid empty string for an empty subject, so the
/// result survives being copied, compared and coalesced.
#[test]
fn test_preg_replace_callback_empty_subject_returns_empty_string() {
    let out = compile_and_run(
        r#"<?php
$callback = static fn (array $matches): string => "[" . $matches[0] . "]";
$empty = preg_replace_callback("/x/", $callback, "");
$kept = $empty;
echo "(", $kept, ")", strlen($kept), "|";
echo "(", preg_replace_callback("/x/", $callback, "") ?? "null", ")|";
echo $empty === "" ? "empty" : "other", "|";
echo preg_replace_callback("/x/", $callback, "axb");
"#,
    );
    assert_eq!(out, "()0|()|empty|a[x]b");
}

/// Verifies regex callback matches remain an array when the closure captures arrays and strings.
#[test]
fn test_preg_replace_callback_match_array_with_captures() {
    let out = compile_and_run(
        r#"<?php
$resolving = ["known" => true];
$prefix = "value:";
$result = preg_replace_callback(
    "/%([^%]+)%/",
    function (array $match) use ($resolving, $prefix): string {
        $key = $match[1];
        return $resolving[$key] ? $prefix . $key : "missing";
    },
    "%known%"
);
echo $result;
"#,
    );
    assert_eq!(out, "value:known");
}

/// Verifies regex callbacks preserve their match array when they capture lexical state and `$this`.
#[test]
fn test_preg_replace_callback_match_array_with_this_and_captures() {
    let out = compile_and_run(
        r#"<?php
class RegexCallbackState {
    private array $resolving = ["known" => true];
    private string $prefix = "value:";

    public function resolve(string $value, array $resolving = []): string {
        preg_match("/^%([^%\\s]+)%$/", $value, $match);

        return preg_replace_callback(
            "/%%|%([^%\\s]+)%/",
            function ($match) use ($resolving, $value) {
                $key = $match[1];
                return $resolving[$key] ? $this->prefix . $key : $value;
            },
            $value
        );
    }
}
eval('$state = new RegexCallbackState(); $resolving = []; $resolving["known"] = true; echo $state->resolve("%known%", $resolving);');
"#,
    );
    assert_eq!(out, "value:known");
}

/// Verifies nested regex replacement callbacks preserve each invocation's match array.
#[test]
fn test_preg_replace_callback_nested_match_arrays() {
    let out = compile_and_run(
        r#"<?php
class NestedRegexCallbackState {
    private array $parameters = ["outer" => "%inner%", "inner" => "done"];

    public function resolve(string $value, array $resolving = []): string {
        preg_match("/^%([^%\\s]+)%$/", $value, $match);

        return preg_replace_callback(
            "/%%|%([^%\\s]+)%/",
            function ($match) use ($resolving, $value) {
                if (!isset($match[1])) {
                    return "%%";
                }

                $key = $match[1];
                if (isset($resolving[$key])) {
                    return "circular";
                }

                $resolving[$key] = true;

                return $this->resolve($this->parameters[$key], $resolving);
            },
            $value
        );
    }
}
eval('$state = new NestedRegexCallbackState(); echo $state->resolve("%outer%", []);');
"#,
    );
    assert_eq!(out, "done");
}

/// Verifies repeated regex callbacks keep their capture-array pointer across many replacements.
#[test]
fn test_preg_replace_callback_many_match_arrays() {
    let out = compile_and_run(
        r#"<?php
$resolving = ["known" => true];
$prefix = "value:";
$subject = str_repeat("%known%", 64);
echo preg_replace_callback(
    "/%%|%([^%\\s]+)%/",
    function ($match) use ($resolving, $prefix) {
        $key = $match[1];

        return $resolving[$key] ? $prefix . $key : "missing";
    },
    $subject
);
"#,
    );
    assert_eq!(out, "value:known".repeat(64));
}

/// Verifies an instance call preserves an array argument that follows a string argument.
#[test]
fn test_interface_method_materializes_omitted_array_after_mixed_argument() {
    let out = compile_and_run(
        r#"<?php
interface ArrayAfterStringForwarderContract {
    public function outer(mixed $value): string;
}

class ArrayAfterStringForwarder implements ArrayAfterStringForwarderContract {
    private array $values = ["value"];

    public function inner(string $value, array $context): string {
        return $value . ":" . $context["answer"];
    }

    public function outer(mixed $value, array $context = ["answer" => "done"]): string {
        return $this->inner($value, $context);
    }

    public function run(): string {
        foreach ($this->values as $value) {
            return $this->outer($value);
        }

        return "";
    }
}

function invokeArrayAfterStringForwarder(ArrayAfterStringForwarderContract $forwarder, mixed $value): string {
    return $forwarder->outer($value);
}

echo invokeArrayAfterStringForwarder(new ArrayAfterStringForwarder(), "value");
"#,
    );
    assert_eq!(out, "value:done");
}

/// Verifies literal pattern arrays apply each callback replacement in source order.
#[test]
fn test_preg_replace_callback_literal_pattern_array() {
    let out = compile_and_run(
        r#"<?php
$calls = 0;
$result = preg_replace_callback(
    ["/[a-z]+/", "/[0-9]+/"],
    static function (array $matches) use (&$calls): string {
        ++$calls;
        return "[" . strtoupper($matches[0]) . "]";
    },
    "ab12"
);
echo $result, "|", $calls;
"#,
    );
    assert_eq!(out, "[AB][12]|2");
}

/// Verifies callback replacement honors the limit and initializes its by-reference counter.
#[test]
fn test_preg_replace_callback_limit_and_count() {
    let out = compile_and_run(
        r#"<?php
$result = preg_replace_callback(
    "/[0-9]+/",
    function($matches): string { return "[" . $matches[0] . "]"; },
    "a1 b22 c333",
    2,
    $count
);
echo $result . "|" . $count;
"#,
    );
    assert_eq!(out, "a[1] b[22] c333|2");
}

/// Verifies the regex functions accept PHP's other delimiters: any punctuation byte, and the
/// four bracket pairs, with modifiers after the closing delimiter.
#[test]
fn test_preg_functions_accept_non_slash_delimiters() {
    let out = compile_and_run(
        r#"<?php
echo preg_match('~^/a$~', '/a'), preg_match('#^/a$#', '/a'), preg_match('!^/a$!', '/a');
echo preg_match('{^/a$}', '/a'), preg_match('(^/a$)', '/a'), preg_match('[^/a$]', '/a'), preg_match('<^/a$>', '/a');
echo preg_match('~^/A$~i', '/a'), preg_match('~^x~', '/a'), "|";
echo preg_match('~^/([^/]+)$~', '/Ada', $m), $m[1], "|";
echo preg_replace('~^/([^/]+)$~', '$1', '/Ada'), preg_replace('#a#i', 'b', 'AaA'), "|";
echo preg_replace_callback('#\d+#', static fn (array $matches): string => '<' . $matches[0] . '>', 'a1b22'), "|";
echo implode(',', preg_split('~,~', 'x,y,z'));
"#,
    );
    assert_eq!(out, "111111110|1Ada|Adabbb|a<1>b<22>|x,y,z");
}

/// Verifies a control byte other than whitespace (DEL) and a byte above ASCII delimit a pattern,
/// as in PHP, which rejects only alphanumerics, backslash, NUL and whitespace.
#[test]
fn test_preg_functions_accept_non_printable_delimiters() {
    let out = compile_and_run(
        "<?php\necho preg_match(\"\\x7f^a$\\x7f\", 'a'), preg_match(\"\\xa7^a$\\xa7i\", 'A'), \"|\";\n\
         echo preg_replace(\"\\x01b\\x01\", 'c', 'abc');\n",
    );
    assert_eq!(out, "11|acc");
}

/// Verifies `preg_replace_callback` exposes both complete match `$matches[0]` and numbered
/// capture groups `$matches[1]`, `$matches[2]` to the closure.
#[test]
fn test_preg_replace_callback_capture_groups() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace_callback(
    "/([a-z]+)-([0-9]+)/",
    function($matches) {
        return $matches[1] . ":" . $matches[2];
    },
    "id-42 and item-7"
);
"#,
    );
    assert_eq!(out, "id:42 and item:7");
}

/// Verifies `preg_replace_callback` materializes captures beyond `$matches[9]`.
#[test]
fn test_preg_replace_callback_capture_groups_beyond_nine() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace_callback(
    "/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)/",
    function($matches) {
        return $matches[10] . $matches[11] . $matches[12];
    },
    "abcdefghijkl"
);
"#,
    );
    assert_eq!(out, "jkl");
}

/// Verifies `preg_replace_callback` materializes every compiled capture group beyond the
/// old fixed 99-capture runtime window.
#[test]
fn test_preg_replace_callback_capture_groups_beyond_ninety_nine() {
    let out = compile_and_run(
        r#"<?php
$pattern = "/";
$subject = "";
for ($i = 1; $i <= 105; $i = $i + 1) {
    $pattern = $pattern . "(.)";
    $subject = $subject . ($i === 105 ? "z" : "a");
}
$pattern = $pattern . "/";
echo preg_replace_callback(
    $pattern,
    function($matches) {
        return count($matches) . ":" . $matches[105];
    },
    $subject
);
"#,
    );
    assert_eq!(out, "106:z");
}

/// Verifies `preg_replace_callback` keeps interior unmatched captures as empty strings
/// while omitting the trailing unmatched capture group from the callback array.
#[test]
fn test_preg_replace_callback_unmatched_interior_capture_is_empty() {
    let out = compile_and_run(
        r#"<?php
echo preg_replace_callback(
    "/(a)?(b)(c)?/",
    function($matches) {
        return count($matches) . ":" . $matches[1] . ":" . $matches[2];
    },
    "b"
);
"#,
    );
    assert_eq!(out, "3::b");
}

/// Verifies `preg_replace_callback` closure captures a by-value `use` variable and the captured
/// value is available inside the callback for constructing the replacement string.
#[test]
fn test_preg_replace_callback_closure_capture_by_value() {
    let out = compile_and_run(
        r#"<?php
$prefix = "n:";
echo preg_replace_callback(
    "/([0-9]+)/",
    function($matches) use ($prefix) {
        return $prefix . $matches[1];
    },
    "a1 b22"
);
"#,
    );
    assert_eq!(out, "an:1 bn:22");
}

/// Verifies `preg_replace_callback` closure captures a variable by reference (`use &$count`);
/// mutations inside the callback are visible to the caller after the call.
#[test]
fn test_preg_replace_callback_closure_capture_by_ref() {
    let out = compile_and_run(
        r#"<?php
$count = 0;
$result = preg_replace_callback(
    "/[0-9]+/",
    function($matches) use (&$count) {
        $count = $count + 1;
        return "[" . $count . ":" . $matches[0] . "]";
    },
    "a1 b22"
);
echo $result . "|" . $count;
"#,
    );
    assert_eq!(out, "a[1:1] b[2:22]|2");
}

/// Verifies a captured closure variable used by `preg_replace_callback()` reads captures
/// from the stored descriptor rather than from the reassigned source local.
#[test]
fn test_preg_replace_callback_closure_variable_uses_descriptor_capture_after_reassign() {
    let out = compile_and_run(
        r#"<?php
$prefix = "old:";
$cb = function(array $matches) use ($prefix): string {
    return $prefix;
};
$prefix = "new:";
echo preg_replace_callback("/[0-9]+/", $cb, "a1 b22");
"#,
    );
    assert_eq!(out, "aold: bold:");
}

/// Verifies a method first-class callable passed as a `callable` parameter to
/// `preg_replace_callback()` keeps the receiver captured in the descriptor.
#[test]
fn test_preg_replace_callback_method_parameter_uses_descriptor_receiver() {
    let out = compile_and_run(
        r#"<?php
class RegexFormatter {
    public function __construct(private string $prefix) {}

    public function replace(array $matches): string {
        return $this->prefix;
    }
}

function run_regex(callable $cb): void {
    echo preg_replace_callback("/[A-Z]/", $cb, "AB");
}

run_regex((new RegexFormatter("descriptor:"))->replace(...));
"#,
    );
    assert_eq!(out, "descriptor:descriptor:");
}

/// Verifies callable-array regex callbacks route through descriptor environments.
#[test]
fn test_preg_replace_callback_callable_array_variable_preserves_receiver() {
    let out = compile_and_run(
        r#"<?php
class RegexArrayFormatter {
    public string $prefix = "";

    public function replace(array $matches): string {
        return $this->prefix;
    }
}

$first = new RegexArrayFormatter();
$first->prefix = "first:";
$second = new RegexArrayFormatter();
$second->prefix = "second:";
$callback = [$first, "replace"];
$first = $second;
echo preg_replace_callback("/[A-Z]/", $callback, "AB");
"#,
    );
    assert_eq!(out, "first:first:");
}

/// Verifies runtime-selected instance callable arrays route regex callbacks through descriptors.
#[test]
fn test_preg_replace_callback_runtime_selected_instance_callable_array() {
    let out = compile_and_run(
        r#"<?php
class RuntimeRegexArrayFormatter {
    public string $prefix = "";

    public function replace(array $matches): string {
        return $this->prefix . count($matches);
    }
}

$first = new RuntimeRegexArrayFormatter();
$first->prefix = "I:";
$second = new RuntimeRegexArrayFormatter();
$second->prefix = "bad:";
$method = "replace";
$callback = [$first, $method];
$first = $second;
echo preg_replace_callback("/[A-Z]/", $callback, "AB");
"#,
    );
    assert_eq!(out, "I:1I:1");
}

/// Verifies runtime-selected static callable arrays route regex callbacks through descriptors.
#[test]
fn test_preg_replace_callback_runtime_selected_static_callable_array() {
    let out = compile_and_run(
        r#"<?php
class RuntimeRegexStaticFormatter {
    public static function replace(array $matches): string {
        return "S:" . count($matches);
    }
}

$class = "RuntimeRegexStaticFormatter";
$method = "replace";
$callback = [$class, $method];
echo preg_replace_callback("/[A-Z]/", $callback, "AB");
"#,
    );
    assert_eq!(out, "S:1S:1");
}

/// Verifies runtime string user callbacks route `preg_replace_callback()` through descriptors.
#[test]
fn test_preg_replace_callback_runtime_string_user_callback() {
    let out = compile_and_run(
        r#"<?php
function runtime_regex_replace(array $matches): string {
    return "U" . count($matches);
}

$callback = "runtime_regex_replace";
echo preg_replace_callback("/[A-Z]/", $callback, "AB");
"#,
    );
    assert_eq!(out, "U1U1");
}

/// Literal, propagated-string and first-class regex callbacks share the boxed PHP array boundary.
#[test]
fn test_preg_replace_callback_literal_and_callable_share_boxed_array_abi() {
    let out = compile_and_run(r#"<?php
function boxed_regex_matches(array $matches): string {
    return $matches[1] . count($matches);
}
echo preg_replace_callback('/([A-Z])/', 'boxed_regex_matches', 'AB'), "|";
$name = 'boxed_regex_matches';
echo preg_replace_callback('/([A-Z])/', $name, 'CD'), "|";
$callback = boxed_regex_matches(...);
echo preg_replace_callback('/([A-Z])/', $callback, 'EF');
"#);
    assert_eq!(out, "A2B2|C2D2|E2F2");
}

/// Verifies runtime string static-method callbacks route regex replacements through descriptors.
#[test]
fn test_preg_replace_callback_runtime_string_static_method_callback() {
    let out = compile_and_run(
        r#"<?php
class RuntimeStringRegexFormatter {
    public static function replace(array $matches): string {
        return "S" . count($matches);
    }
}

$callback = "RuntimeStringRegexFormatter::replace";
echo preg_replace_callback("/[A-Z]/", $callback, "AB");
"#,
    );
    assert_eq!(out, "S1S1");
}

/// Verifies a branch-selected first-class callable keeps the selected descriptor
/// environment when passed directly to `preg_replace_callback()`.
#[test]
fn test_preg_replace_callback_branch_selected_method_descriptor() {
    let out = compile_and_run(
        r#"<?php
class RegexFormatter {
    public function __construct(private string $prefix) {}

    public function replace(array $matches): string {
        return $this->prefix;
    }
}

$left = new RegexFormatter("left:");
$right = new RegexFormatter("right:");
$useRight = true;
echo preg_replace_callback("/[A-Z]/", $useRight ? $right->replace(...) : $left->replace(...), "AB");
"#,
    );
    assert_eq!(out, "right:right:");
}

/// Verifies `preg_split` splits a string on a comma delimiter and returns an indexed array
/// with all 3 parts.
#[test]
fn test_preg_split_simple() {
    let out = compile_and_run(
        r#"<?php
$parts = preg_split("/,/", "a,b,c");
echo count($parts) . "|" . $parts[0] . "|" . $parts[1] . "|" . $parts[2];
"#,
    );
    assert_eq!(out, "3|a|b|c");
}

/// Verifies `preg_split` with a regex pattern `"/[ ]+/"` splits on one or more spaces
/// and discards empty trailing parts.
#[test]
fn test_preg_split_whitespace() {
    let out = compile_and_run(
        r#"<?php
$parts = preg_split("/[ ]+/", "hello   world");
echo count($parts) . "|" . $parts[0] . "|" . $parts[1];
"#,
    );
    assert_eq!(out, "2|hello|world");
}

/// A boxed `mixed` subject keeps the pattern intact for `preg_split()` and
/// `preg_replace_callback()`: scalar coercion must not clobber the ABI registers.
#[test]
fn test_preg_split_and_callback_keep_pattern_with_mixed_subject() {
    let out = compile_and_run(
        r#"<?php
function box(mixed $v): mixed { return $v; }
var_dump(preg_split("/1/", box(123)));
var_dump(preg_replace_callback("/1/", fn($m) => "Y", box(123)));
var_dump(preg_replace("/1/", "X", box(123)));
var_dump(preg_match("/1/", box(123)));
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  string(0) \"\"\n  [1]=>\n  string(2) \"23\"\n}\n\
         string(3) \"Y23\"\nstring(3) \"X23\"\nint(1)\n"
    );
}

/// Verifies `preg_split` applies limit, delimiter capture, and offset capture flags.
#[test]
fn test_preg_split_limit_delimiter_and_offset_capture() {
    let out = compile_and_run(
        r#"<?php
$parts = preg_split("/([,])/", "a,b,c", 2, PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_OFFSET_CAPTURE);
echo count($parts) . "|";
foreach ($parts as $part) {
    echo $part[0] . "@" . $part[1] . ";";
}
"#,
    );
    assert_eq!(out, "3|a@0;,@1;b,c@2;");
}

/// Verifies `preg_split` delimiter capture materializes capture groups beyond the old
/// fixed 99-capture runtime window.
#[test]
fn test_preg_split_delimiter_capture_beyond_ninety_nine() {
    let out = compile_and_run(
        r#"<?php
$pattern = "/";
$subject = "";
for ($i = 1; $i <= 105; $i = $i + 1) {
    $pattern = $pattern . "(.)";
    $subject = $subject . ($i === 105 ? "z" : "a");
}
$pattern = $pattern . "/";
$parts = preg_split($pattern, $subject, -1, PREG_SPLIT_NO_EMPTY | PREG_SPLIT_DELIM_CAPTURE);
echo count($parts);
echo ":";
echo $parts[104];
"#,
    );
    assert_eq!(out, "105:z");
}

/// Verifies `preg_replace` with the `i` modifier performs case-insensitive substitution.
#[test]
fn test_preg_replace_case_insensitive() {
    let out = compile_and_run(r#"<?php echo preg_replace("/WORLD/i", "PHP", "hello World");"#);
    assert_eq!(out, "hello PHP");
}

/// Verifies `preg_replace` interprets `$1`, `$2` backreferences in the replacement string
/// using the matched capture groups.
#[test]
fn test_preg_replace_dollar_backreferences() {
    let out = compile_and_run(
        r#"<?php echo preg_replace("/([a-z]+) ([a-z]+)/", '$2, $1', "hello world");"#,
    );
    assert_eq!(out, "world, hello");
}

/// Verifies `preg_replace` interprets `\1`, `\2` backreferences in the replacement string
/// using the matched capture groups.
#[test]
fn test_preg_replace_backslash_backreferences() {
    let out = compile_and_run(r#"<?php echo preg_replace("/([0-9]+)-([0-9]+)/", "\\2/\\1", "12-34");"#);
    assert_eq!(out, "34/12");
}

/// Verifies `preg_replace` expands two-digit replacement backreferences and leaves a
/// third digit literal, matching PHP's `$99` / `$990` parsing.
#[test]
fn test_preg_replace_two_digit_backreferences() {
    let out = compile_and_run(
        r#"<?php
$pattern = "/";
$subject = "";
for ($i = 1; $i <= 99; $i = $i + 1) {
    $pattern = $pattern . "(.)";
    $subject = $subject . ($i === 99 ? "z" : "a");
}
$pattern = $pattern . "/";
echo preg_replace($pattern, '$99-$990-$100', $subject);
"#,
    );
    assert_eq!(out, "z-z0-a0");
}

/// Verifies `preg_replace` with a pattern containing an optional capture group renders an
/// unmatched group as an empty string in the replacement (e.g. "(a)(b)?" with "a" → "[a][]").
#[test]
fn test_preg_replace_unmatched_capture_backreference_is_empty() {
    let out = compile_and_run(r#"<?php echo preg_replace("/(a)(b)?/", '[$1][$2]', "a");"#);
    assert_eq!(out, "[a][]");
}
// is_callable() — compile-time decisions for string literals (catalog
// lookup) and Callable-typed values (closures + first-class callables).

/// Verifies `is_callable("json_encode")` returns true for a known built-in function (lowercase).
#[test]
fn test_is_callable_known_builtin_returns_true() {
    let out = compile_and_run(r#"<?php echo is_callable("json_encode") ? "y" : "n";"#);
    assert_eq!(out, "y");
}

/// Verifies `is_callable("nope_xyz_no_such_fn")` returns false for a string that does not
/// correspond to any declared function.
#[test]
fn test_is_callable_unknown_string_returns_false() {
    let out = compile_and_run(r#"<?php echo is_callable("nope_xyz_no_such_fn") ? "y" : "n";"#);
    assert_eq!(out, "n");
}

/// Verifies `is_callable` performs case-insensitive lookup for built-in function names.
#[test]
fn test_is_callable_case_insensitive_builtin() {
    let out = compile_and_run(r#"<?php echo is_callable("Json_Encode") ? "y" : "n";"#);
    assert_eq!(out, "y");
}

/// Verifies `is_callable("JSON_DECODE")` (all uppercase) still returns true for the built-in
/// `json_decode` function, confirming case-insensitive builtin resolution.
#[test]
fn test_is_callable_uppercase_builtin() {
    let out = compile_and_run(r#"<?php echo is_callable("JSON_DECODE") ? "y" : "n";"#);
    assert_eq!(out, "y");
}

/// Verifies `is_callable` recognises a user-defined function by its string name.
#[test]
fn test_is_callable_user_function_returns_true() {
    let out = compile_and_run(
        r#"<?php
            function my_user_fn() { return 1; }
            echo is_callable("my_user_fn") ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies `is_callable` returns true when passed a closure (anonymous function object).
#[test]
fn test_is_callable_closure_returns_true() {
    let out = compile_and_run(
        r#"<?php
            $f = function() { return 42; };
            echo is_callable($f) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies `is_callable` returns true for a first-class callable created from a built-in function
/// (e.g. `json_encode(...)`).
#[test]
fn test_is_callable_first_class_callable_returns_true() {
    let out = compile_and_run(
        r#"<?php
            $f = json_encode(...);
            echo is_callable($f) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies `is_callable` returns false for a plain integer.
#[test]
fn test_is_callable_int_returns_false() {
    let out = compile_and_run(r#"<?php echo is_callable(42) ? "y" : "n";"#);
    assert_eq!(out, "n");
}

/// Verifies `is_callable` returns false for a boolean.
#[test]
fn test_is_callable_bool_returns_false() {
    let out = compile_and_run(r#"<?php echo is_callable(true) ? "y" : "n";"#);
    assert_eq!(out, "n");
}

/// Verifies `is_callable` correctly resolves a dynamic string (function argument) that names a
/// built-in function, demonstrating runtime catalog lookup.
#[test]
fn test_is_callable_dynamic_builtin_string_returns_true() {
    let out = compile_and_run(
        r#"<?php
            function check(string $name) {
                return is_callable($name) ? "y" : "n";
            }
            echo check("JSON_ENCODE");
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies the runtime builtin lookup behind a dynamic `is_callable()` finds names in both
/// table ranges (PHP builtins and elephc extension builtins such as `buffer_new`), whatever
/// their case or a leading `\`, and refuses near misses that share a prefix with a builtin.
///
/// The lookup binary-searches each sorted range, so names on either side of an `_` boundary
/// (`array_map`, `arraymap`) and prefixes (`str`, `strlen_`) exercise its ordering.
#[test]
fn test_is_callable_dynamic_builtin_lookup_covers_both_table_ranges() {
    let out = compile_and_run(
        r#"<?php
            $names = explode(",", "abs,ARRAY_MAP,arraymap,Strlen,str,strlen_,\\ucfirst,buffer_new,BUFFER_NEW,zzz_missing,a");
            foreach ($names as $name) { echo is_callable($name) ? "y" : "n"; }
        "#,
    );
    assert_eq!(out, "yynynnyyynn");
}

/// Verifies `is_callable` correctly resolves a dynamic string (function argument) that names a
/// user-defined function, demonstrating runtime catalog lookup for user functions.
#[test]
fn test_is_callable_dynamic_user_function_string_returns_true() {
    let out = compile_and_run(
        r#"<?php
            function target_fn() { return 1; }
            function check(string $name) {
                return is_callable($name) ? "y" : "n";
            }
            echo check("target_fn");
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies a dynamic `is_callable()` matches user function names case-insensitively and accepts
/// one leading `\` on user, builtin and `Class::method` names, as PHP resolves them, while two
/// leading separators name nothing.
///
/// User functions used to match only their exact spelling, and a fully qualified `"\name"`
/// was never callable.
#[test]
fn test_is_callable_dynamic_names_ignore_case_and_a_leading_backslash() {
    let out = compile_and_run(
        r#"<?php
            function my_helper() { return 1; }
            class Foo { public static function bar() {} }
            new Foo();
            foreach (explode(",", "MY_HELPER,\\my_helper,\\StrLen,\\\\strlen,\\Foo::bar,\\\\Foo::bar,\\") as $name) {
                echo is_callable($name) ? "y" : "n";
            }
        "#,
    );
    assert_eq!(out, "yyynynn");
}

/// Verifies `is_callable` returns false when a dynamic string names a function that does not exist.
#[test]
fn test_is_callable_dynamic_unknown_string_returns_false() {
    let out = compile_and_run(
        r#"<?php
            function check(string $name) {
                return is_callable($name) ? "y" : "n";
            }
            echo check("missing_callable_name");
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies `is_callable` returns true for the string `"ClassName::staticMethod"` when the
/// method exists and is public static.
#[test]
fn test_is_callable_dynamic_static_method_string_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class MathBox {
                public static function double($n) {
                    return $n * 2;
                }
            }
            function check(string $name) {
                return is_callable($name) ? "y" : "n";
            }
            echo check("MathBox::double");
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable object method array returns true.
#[test]
fn test_is_callable_object_method_array_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class Greeter {
                public function hello() {
                    return "hi";
                }
            }
            $obj = new Greeter();
            $cb = [$obj, "hello"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable inherited object method array returns true.
#[test]
fn test_is_callable_inherited_object_method_array_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class BaseGreeter {
                public function hello() {
                    return "hi";
                }
            }
            class ChildGreeter extends BaseGreeter {}
            $obj = new ChildGreeter();
            $cb = [$obj, "hello"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable object method array missing method returns false.
#[test]
fn test_is_callable_object_method_array_missing_method_returns_false() {
    let out = compile_and_run(
        r#"<?php
            class Greeter {
                public function hello() {
                    return "hi";
                }
            }
            $obj = new Greeter();
            $cb = [$obj, "missing"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies a callable array naming a method the class does not declare is callable when the
/// class implements `__call`, matching PHP's magic-method dispatch.
#[test]
fn test_is_callable_object_method_array_missing_method_with_call_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class Greeter {
                public function __call(string $name, array $args) {
                    return "hi";
                }
            }
            $obj = new Greeter();
            echo is_callable([$obj, "missing"]) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies a declared public method remains callable on a class that also implements `__call`.
#[test]
fn test_is_callable_object_method_array_declared_method_with_call_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class Greeter {
                public function __call(string $name, array $args) {
                    return "magic";
                }
                public function hello() {
                    return "hi";
                }
            }
            $obj = new Greeter();
            echo is_callable([$obj, "hello"]) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies `__call` alone does NOT make the OBJECT callable: only `__invoke` does. Without
/// this guard the array probe's `__call` fallback would leak into `is_callable($obj)`.
#[test]
fn test_is_callable_object_with_only_call_returns_false() {
    let out = compile_and_run(
        r#"<?php
            class Greeter {
                public function __call(string $name, array $args) {
                    return "hi";
                }
            }
            $obj = new Greeter();
            echo is_callable($obj) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies is callable class string static method array returns true.
#[test]
fn test_is_callable_class_string_static_method_array_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class MathBox {
                public static function double($n) {
                    return $n * 2;
                }
            }
            $class = "MathBox";
            $cb = [$class, "double"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable class string static method array is case insensitive.
#[test]
fn test_is_callable_class_string_static_method_array_is_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
            class MathBox {
                public static function double($n) {
                    return $n * 2;
                }
            }
            $class = "mathbox";
            $cb = [$class, "DOUBLE"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable class string static method array missing returns false.
#[test]
fn test_is_callable_class_string_static_method_array_missing_returns_false() {
    let out = compile_and_run(
        r#"<?php
            class MathBox {
                public static function double($n) {
                    return $n * 2;
                }
            }
            $class = "MathBox";
            $cb = [$class, "missing"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies is callable class string static method array rejects non public.
#[test]
fn test_is_callable_class_string_static_method_array_rejects_non_public() {
    let out = compile_and_run(
        r#"<?php
            class MathBox {
                protected static function hidden() {
                    return 2;
                }
            }
            $class = "MathBox";
            $cb = [$class, "hidden"];
            echo is_callable($cb) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies is callable invokable object returns true.
#[test]
fn test_is_callable_invokable_object_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class Task {
                public function __invoke() {
                    return 1;
                }
            }
            $task = new Task();
            echo is_callable($task) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable inherited invokable object returns true.
#[test]
fn test_is_callable_inherited_invokable_object_returns_true() {
    let out = compile_and_run(
        r#"<?php
            class BaseTask {
                public function __invoke() {
                    return 1;
                }
            }
            class ChildTask extends BaseTask {}
            $task = new ChildTask();
            echo is_callable($task) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "y");
}

/// Verifies is callable plain object returns false.
#[test]
fn test_is_callable_plain_object_returns_false() {
    let out = compile_and_run(
        r#"<?php
            class Task {
                public function run() {
                    return 1;
                }
            }
            $task = new Task();
            echo is_callable($task) ? "y" : "n";
        "#,
    );
    assert_eq!(out, "n");
}

/// Verifies date_default_timezone_get() returns "UTC" when no default timezone has been set.
#[test]
fn test_date_default_timezone_get_defaults_to_utc() {
    let out = compile_and_run(r#"<?php echo date_default_timezone_get();"#);
    assert_eq!(out, "UTC");
}

/// Verifies date_default_timezone_set() stores the identifier and date_default_timezone_get()
/// returns it verbatim.
#[test]
fn test_date_default_timezone_set_get_roundtrip() {
    let out = compile_and_run(
        r#"<?php date_default_timezone_set("Europe/Paris"); echo date_default_timezone_get();"#,
    );
    assert_eq!(out, "Europe/Paris");
}

/// Verifies date_default_timezone_set() makes date() format in the chosen IANA zone with correct
/// DST offsets (via libc + the system tz database). 2024-07-01 12:00 UTC is summer, so Paris is
/// CEST (+2 → 14:00) and New York is EDT (-4 → 08:00); UTC stays 12:00.
#[test]
fn test_date_default_timezone_set_shifts_date_with_dst() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date("H:i", 1719835200), ",";
date_default_timezone_set("America/New_York");
echo date("H:i", 1719835200), ",";
date_default_timezone_set("UTC");
echo date("H:i", 1719835200);
"#,
    );
    assert_eq!(out, "14:00,08:00,12:00");
}

/// Verifies date_default_timezone_set() returns the PHP boolean true.
#[test]
fn test_date_default_timezone_set_returns_true() {
    let out =
        compile_and_run(r#"<?php echo date_default_timezone_set("Europe/Paris") ? "y" : "n";"#);
    assert_eq!(out, "y");
}

/// Verifies the date() 'P' specifier (UTC offset as +hh:mm) reflects the configured zone and its
/// daylight-saving state: Europe/Paris is CEST (+02:00) on 2024-07-01 but CET (+01:00) on 2024-01-01.
#[test]
fn test_date_offset_specifier_p_paris_summer_winter() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date("P", 1719835200), ",", date("P", 1704110400);
"#,
    );
    assert_eq!(out, "+02:00,+01:00");
}

/// Verifies the date() 'p' specifier: like 'P' for a non-zero offset (+02:00 in Paris summer)
/// but the literal 'Z' when the offset is zero (gmdate, or a UTC default zone).
#[test]
fn test_date_offset_specifier_lower_p_z_for_utc() {
    let out = compile_and_run(
        r#"<?php
echo gmdate("p", 0), ",", date("p", 0), ",";
date_default_timezone_set("Europe/Paris");
echo date("p", 1719835200), ",", date("p", 1704110400);
"#,
    );
    assert_eq!(out, "Z,Z,+02:00,+01:00");
}

/// Verifies the date() 'B' specifier (Swatch Internet Time): beats of the UTC+1 day,
/// zero-padded to three digits, independent of the configured timezone, with floor-mod
/// semantics for pre-epoch timestamps. Values cross-checked against PHP.
#[test]
fn test_date_swatch_beats_specifier() {
    let out = compile_and_run(
        r#"<?php
echo date("B", 0), ",", date("B", -3600), ",", date("B", -7200), ",", date("B", 1719837000), ",";
date_default_timezone_set("Europe/Paris");
echo date("B", 1719837000), ",", gmdate("B", 1719837000);
"#,
    );
    assert_eq!(out, "041,000,958,562,562,562");
}

/// Verifies the date() 'O' (+hhmm, no colon) and 'Z' (offset in seconds) specifiers for a positive
/// (east-of-UTC) zone: Europe/Paris in summer is +0200 / 7200 seconds.
#[test]
fn test_date_offset_specifiers_o_and_z_paris() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date("O", 1719835200), ",", date("Z", 1719835200);
"#,
    );
    assert_eq!(out, "+0200,7200");
}

/// Verifies the offset specifiers render the leading minus sign for a negative (west-of-UTC) zone:
/// America/New_York in summer is EDT, i.e. -04:00 / -0400 / -14400 seconds.
#[test]
fn test_date_offset_specifiers_negative_new_york() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("America/New_York");
echo date("P", 1719835200), ",", date("O", 1719835200), ",", date("Z", 1719835200);
"#,
    );
    assert_eq!(out, "-04:00,-0400,-14400");
}

/// Verifies gmdate()'s offset specifiers are always the UTC zero offset regardless of the configured
/// default zone: '+00:00' / '+0000' / '0'.
#[test]
fn test_gmdate_offset_specifiers_are_utc() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo gmdate("P", 1719835200), ",", gmdate("O", 1719835200), ",", gmdate("Z", 1719835200);
"#,
    );
    assert_eq!(out, "+00:00,+0000,0");
}

/// Verifies the offset specifier composes into a full ISO-8601 timestamp (the common date() use case
/// for 'P'). The escaped \T is a literal separator; Paris summer yields the +02:00 offset.
#[test]
fn test_date_offset_specifier_iso8601() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date('Y-m-d\TH:i:sP', 1719835200);
"#,
    );
    assert_eq!(out, "2024-07-01T14:00:00+02:00");
}

/// Verifies elephc defaults the timezone to UTC (matching PHP) when date_default_timezone_set was
/// never called: date()/strtotime()/mktime() of a known UTC instant use the UTC wall clock rather
/// than the host machine's local zone, so output is deterministic regardless of the build host.
#[test]
fn test_timezone_defaults_to_utc_without_set() {
    // 1719835200 = 2024-07-01 12:00:00 UTC. PHP prints 12:00 here without any tz configuration.
    let out = compile_and_run(r#"<?php echo date("Y-m-d H:i", 1719835200);"#);
    assert_eq!(out, "2024-07-01 12:00");
    // mktime() builds the timestamp in the same default (UTC) zone, so it round-trips exactly.
    let rt = compile_and_run(r#"<?php echo mktime(12, 0, 0, 7, 1, 2024);"#);
    assert_eq!(rt, "1719835200");
}

/// Verifies the date() 'e' (timezone identifier) and 'T' (abbreviation) specifiers reflect the
/// configured zone and its daylight-saving state: Europe/Paris is "Europe/Paris" with "CEST" in
/// summer and "CET" in winter.
#[test]
fn test_date_timezone_name_specifiers_paris() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date("e", 1719835200), "|", date("T", 1719835200), "|", date("T", 1704110400);
"#,
    );
    assert_eq!(out, "Europe/Paris|CEST|CET");
}

/// Verifies the 'e' identifier follows the configured zone for date() but is always "UTC" for
/// gmdate() (which formats in UTC regardless of the default zone).
#[test]
fn test_date_e_specifier_gmdate_is_utc() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("America/New_York");
echo date("e", 1719835200), "|", gmdate("e", 1719835200);
"#,
    );
    assert_eq!(out, "America/New_York|UTC");
}

/// Verifies the `I` (daylight-saving flag), `u` (microseconds), and `v` (milliseconds)
/// `date()` specifiers: `I` is 1 only when the zone is in DST at that instant, and `u`/`v`
/// are always all-zero for whole-second Unix timestamps. Previously these emitted the literal
/// specifier letter.
#[test]
fn test_date_specifiers_i_u_v() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo date("I", 1705320000), "|", date("I", 1721044800), "|",
     date("u", 1721044800), "|", date("v", 1721044800);
"#,
    );
    assert_eq!(out, "0|1|000000|000");
}

/// Verifies the composite `c` (ISO 8601) and `r` (RFC 2822) `date()` specifiers, which re-run the
/// formatter over a sub-format and so must compose the date, time, and timezone-offset tokens —
/// including the timezone offset (`+02:00` / `+0200`) and correct restoration of the surrounding
/// format (the `[c]` case puts literal brackets around the expansion). Previously both emitted the
/// literal specifier letter.
#[test]
fn test_date_specifiers_c_and_r() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$a = date("c", 951782400) . "|" . date("r", 951782400);
date_default_timezone_set("Europe/Paris");
$b = date("c", 1719835200) . "|" . date("r", 1719835200) . "|" . date("[c]", 1719835200);
echo $a . "|" . $b;
"#,
    );
    assert_eq!(
        out,
        "2000-02-29T00:00:00+00:00|Tue, 29 Feb 2000 00:00:00 +0000|2024-07-01T14:00:00+02:00|Mon, 01 Jul 2024 14:00:00 +0200|[2024-07-01T14:00:00+02:00]"
    );
}

/// Verifies the no-leading-zero specifiers `n` (month) and `G` (24-hour) render without padding,
/// next to their zero-padded counterparts `m`/`H`. Cross-checked against PHP 8.5: `7|07|9|09`.
#[test]
fn test_date_specifiers_n_and_g_no_pad() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$ts = gmmktime(9, 5, 0, 7, 1, 2024);
echo date("n", $ts), "|", date("m", $ts), "|", date("G", $ts), "|", date("H", $ts);
"#,
    );
    assert_eq!(out, "7|07|9|09");
}

/// Verifies gmmktime() builds a Unix timestamp interpreting the components as UTC (libc timegm),
/// independent of the configured default zone — unlike mktime() which uses the local zone.
#[test]
fn test_gmmktime_is_utc() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
echo gmmktime(12, 0, 0, 7, 1, 2024), "|", mktime(12, 0, 0, 7, 1, 2024);
"#,
    );
    assert_eq!(out, "1719835200|1719828000");
}

/// Regression: `gmmktime()` shares `mktime()`'s six-argument marshaller, so it must likewise unbox
/// `Mixed`/`Union` arguments. `$b["mo"]` and `$a["d"]` are boxed heterogeneous-array cells; before
/// the stack-staging marshaller the boxed pointer of one argument was clobbered by the unbox call
/// of a later one. Both calls use UTC, so the difference must be exactly 0.
#[test]
fn test_gmmktime_unboxes_mixed_args() {
    let out = compile_and_run(
        r#"<?php
$a = ["d" => 15, "tag" => "x"];
$b = ["mo" => 6, "tag" => "y"];
echo gmmktime(0, 0, 0, $b["mo"], $a["d"], 2020) - gmmktime(0, 0, 0, 6, 15, 2020);
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies checkdate() validates Gregorian dates with the full leap-year rule: Feb 29 is valid in
/// 2024 and 2000 (÷400) but not 2023 or 1900 (÷100, not ÷400); April has only 30 days; an
/// out-of-range month is rejected.
#[test]
fn test_checkdate_validates_gregorian_dates() {
    let out = compile_and_run(
        r#"<?php
$r = (checkdate(2, 29, 2024) ? "1" : "0")
   . (checkdate(2, 29, 2023) ? "1" : "0")
   . (checkdate(2, 29, 2000) ? "1" : "0")
   . (checkdate(2, 29, 1900) ? "1" : "0")
   . (checkdate(4, 31, 2024) ? "1" : "0")
   . (checkdate(12, 31, 2024) ? "1" : "0")
   . (checkdate(13, 1, 2024) ? "1" : "0");
echo $r;
"#,
    );
    assert_eq!(out, "1010010");
}

/// Verifies getdate() returns PHP's associative array (string keys plus the integer key 0)
/// decomposing a timestamp: 2024-07-01 12:00 UTC is a Monday in July, day-of-year 182.
#[test]
fn test_getdate_decomposes_timestamp() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$g = getdate(1719835200);
echo $g["seconds"], "|", $g["minutes"], "|", $g["hours"], "|", $g["mday"], "|", $g["wday"], "|",
     $g["mon"], "|", $g["year"], "|", $g["yday"], "|", $g["weekday"], "|", $g["month"], "|",
     $g[0], "|", count($g);
"#,
    );
    assert_eq!(out, "0|0|12|1|1|7|2024|182|Monday|July|1719835200|11");
}

/// Verifies gettimeofday() returns PHP's `[sec, usec, minuteswest, dsttime]` array (4 keys; sec and
/// usec in range) and that gettimeofday(true) returns a float. Asserted against the UTC zone where
/// `minuteswest`/`dsttime` are always 0 (UTC has no DST), so the test is season-independent; the
/// current-time components are checked by range, not exact value.
#[test]
fn test_gettimeofday_array_and_float() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$tv = gettimeofday();
$ok = ($tv["sec"] > 1700000000) && ($tv["usec"] >= 0) && ($tv["usec"] < 1000000)
    && ($tv["minuteswest"] === 0) && ($tv["dsttime"] === 0) && (count($tv) === 4);
echo $ok ? "array_ok" : "array_bad";
echo "|", ((gettimeofday(true) > 1700000000.0) ? "float_ok" : "float_bad");
"#,
    );
    assert_eq!(out, "array_ok|float_ok");
}

/// Verifies `uniqid()` composes `gettimeofday()` and `sprintf` into PHP's 13-hex-digit body,
/// keeps the prefix, and appends php-src's `%.8F` entropy suffix (one digit, a dot, eight
/// decimals: 23 characters without a prefix) under `$more_entropy`. Injected by the
/// version prelude as a pure-PHP declaration (like `zend_version`), so no fixture asserts the
/// clock-dependent value itself.
#[test]
fn test_uniqid_shape_prefix_and_entropy() {
    let out = compile_and_run(
        r#"<?php
$u = uniqid();
echo strlen($u) === 13 ? "len" : "badlen";
echo "|", str_starts_with(uniqid("pre_"), "pre_") ? "prefix" : "badprefix";
$e = uniqid("", true);
$shaped = strlen($e) === 23 && ctype_xdigit(substr($e, 0, 13)) && ctype_digit($e[13])
    && $e[14] === "." && ctype_digit(substr($e, 15));
echo "|", $shaped ? "entropy" : "noentropy:" . $e;
echo "|", strlen(uniqid("p_", true));
"#,
    );
    assert_eq!(out, "len|prefix|entropy|25");
}

/// Verifies `random_bytes()` composes `random_int()`/`chr()` into a `$length`-byte string,
/// rejects a non-positive length with PHP's `ValueError`, and is injected pay-for-use like
/// `uniqid()`.
#[test]
fn test_random_bytes_length_and_value_error() {
    let out = compile_and_run(
        r#"<?php
echo strlen(random_bytes(8)), ":";
echo strlen(random_bytes(64)), ":";
echo random_bytes(16) !== random_bytes(16) ? "diff" : "same", ":";
try {
    random_bytes(0);
} catch (\ValueError $e) {
    echo "value-error";
}
"#,
    );
    assert_eq!(out, "8:64:diff:value-error");
}

/// Verifies strftime()/gmstrftime() translate `%`-specifiers to formatted output: 1:1 mappings,
/// composites (`%T`), the computed day-of-year (`%j`) and century (`%C`), surrounding literal text
/// (letters are escaped so `date()` keeps them literal), and `%%`. 2024-06-15 12:00:00 UTC is a
/// Saturday, day-of-year 167; an explicit timestamp keeps the result deterministic.
#[test]
fn test_strftime_specifiers() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$ts = 1718452800;
echo strftime("%Y-%m-%d %H:%M:%S", $ts), "|", strftime("%A %B %d", $ts), "|", strftime("%j", $ts),
     "|", strftime("Day %d", $ts), "|", strftime("%C", $ts), "|", strftime("100%%", $ts),
     "|", gmstrftime("%T", $ts);
"#,
    );
    assert_eq!(out, "2024-06-15 12:00:00|Saturday June 15|167|Day 15|20|100%|12:00:00");
}

/// Verifies idate() returns the integer value of a single date() specifier (not a string), so the
/// result is usable directly in arithmetic. 2024-06-15 12:00:00 UTC: year 2024, month 6, day 15,
/// hour 12, the raw timestamp for `U`, ISO weekday 6 (Saturday), and leap-year flag 1.
#[test]
fn test_idate_integer_specifiers() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$ts = 1718452800;
echo idate("Y", $ts), "|", idate("m", $ts), "|", idate("d", $ts), "|", idate("H", $ts), "|",
     idate("U", $ts), "|", idate("N", $ts), "|", idate("L", $ts), "|", (idate("Y", $ts) + 1);
"#,
    );
    assert_eq!(out, "2024|6|15|12|1718452800|6|1|2025");
}

/// Verifies localtime() returns the raw struct-tm fields: numeric-indexed by default (tm_mon is
/// 0-based, tm_year is years-since-1900), or tm_*-keyed when the second argument is true.
#[test]
fn test_localtime_numeric_and_associative() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$n = localtime(1719835200);
$a = localtime(1719835200, true);
echo $n[2], ",", $n[4], ",", $n[5], ",", $n[6], "|",
     $a["tm_hour"], ",", $a["tm_mon"], ",", $a["tm_year"], ",", $a["tm_wday"], "|", count($n);
"#,
    );
    assert_eq!(out, "12,6,124,1|12,6,124,1|9");
}

/// Verifies the scalar-returning date builtins work as first-class callables
/// (`checkdate(...)`, `gmmktime(...)`, `strtotime(...)`) — i.e. they are accepted by
/// `first_class_callable_builtin_sig` and dispatch correctly when stored and invoked.
#[test]
fn test_first_class_callable_date_scalars() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$cd = checkdate(...);
$gm = gmmktime(...);
$st = strtotime(...);
echo $cd(2, 29, 2024) ? "y" : "n";
echo $cd(2, 29, 2023) ? "y" : "n";
echo "|", $gm(0, 0, 0, 1, 1, 2000);
echo "|", $st("@946684800");
"#,
    );
    assert_eq!(out, "yn|946684800|946684800");
}

/// Verifies the array-returning date builtins work as first-class callables
/// (`getdate(...)`, `localtime(...)`), preserving PHP's associative key names through
/// the stored-callable invocation path.
#[test]
fn test_first_class_callable_date_arrays() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
$gd = getdate(...);
$lt = localtime(...);
$g = $gd(1719835200);
$a = $lt(1719835200, true);
echo $g["year"], "-", $g["mon"], "-", $g["mday"], "|", $a["tm_year"], ",", $a["tm_mon"];
"#,
    );
    assert_eq!(out, "2024-7-1|124,6");
}

/// Verifies `hrtime(...)` works as a first-class callable and that the stored callable
/// returns a positive nanosecond count when invoked with `$as_number = true`.
#[test]
fn test_first_class_callable_hrtime() {
    let out = compile_and_run(
        r#"<?php
$hr = hrtime(...);
echo $hr(true) > 0 ? "y" : "n";
"#,
    );
    assert_eq!(out, "y");
}

/// Verifies hrtime() returns a [seconds, nanoseconds] pair by default and the total nanoseconds as
/// an int when $as_number is true, with a monotonic (non-decreasing) clock.
#[test]
fn test_hrtime_array_and_nanoseconds() {
    let out = compile_and_run(
        r#"<?php
$a = hrtime();
$b = hrtime(true);
$c = hrtime(true);
echo count($a), "|",
     ((is_int($a[0]) && is_int($a[1]) && $a[1] >= 0 && $a[1] < 1000000000) ? "1" : "0"), "|",
     (is_int($b) ? "1" : "0"), "|",
     (($b > 0 && $c >= $b) ? "1" : "0");
"#,
    );
    assert_eq!(out, "2|1|1|1");
}

/// Verifies `memory_get_usage()` / `memory_get_peak_usage()` report elephc's OWN allocator, and
/// report it consistently: a live allocation raises the live figure by at least its own size,
/// releasing it lowers the live figure again, the peak never falls back, and the `$real_usage`
/// figure (arena bytes carved out) is never below the live figure it contains.
///
/// These are relationships, not magnitudes, because the magnitudes are elephc's and differ from
/// php's by design -- php's Zend MM reports ~481 KB in use and a 2 MB system chunk for the same
/// trivial program where elephc honestly reports under a kilobyte of live heap. What a caller
/// can rely on is the SHAPE, and that is what breaks if the two counters are ever swapped.
#[test]
fn test_memory_reporters_track_the_heap_consistently() {
    let out = compile_and_run(
        r#"<?php
$before = memory_get_usage();
$s = str_repeat("x", 1000000);
$during = memory_get_usage();
$peak = memory_get_peak_usage();
unset($s);
$after = memory_get_usage();
echo (is_int($before) && is_int($during) && is_int($peak)) ? "1" : "0", "|",
     ($during - $before >= 1000000) ? "1" : "0", "|",
     ($after < $during) ? "1" : "0", "|",
     ($peak >= $during) ? "1" : "0", "|",
     (memory_get_peak_usage() >= $peak) ? "1" : "0", "|",
     (memory_get_usage(true) >= memory_get_usage(false)) ? "1" : "0";
"#,
    );
    assert_eq!(out, "1|1|1|1|1|1");
}

/// Verifies the COMPILED and the INTERPRETED path answer from the same heap.
///
/// This is the property that broke: `memory_get_usage()` existed in neither, and an eval
/// fragment calling it was an uncatchable fatal that killed a `--web` worker before it could
/// flush. An eval-local implementation would fix the fatal and still be wrong -- it would
/// describe a different heap. The assertion is that a large allocation made in COMPILED code is
/// visible to a reading made INSIDE eval, and that the peak eval sees is at least the peak the
/// compiled side saw.
#[test]
fn test_memory_reporters_agree_across_the_eval_boundary() {
    let out = compile_and_run(
        r#"<?php
$base = memory_get_usage();
$s = str_repeat("x", 1000000);
$compiled = memory_get_usage();
$compiled_peak = memory_get_peak_usage();
eval('
$seen = memory_get_usage();
echo ($seen >= $compiled) ? "1" : "0", "|";
echo (memory_get_peak_usage() >= $compiled_peak) ? "1" : "0", "|";
echo is_int($seen) ? "1" : "0", "|";
echo (memory_get_usage(true) >= memory_get_usage(false) - 4096) ? "1" : "0";
');
"#,
    );
    assert_eq!(out, "1|1|1|1");
}

/// Verifies `memory_get_usage(...)` survives as a first-class callable, like its `hrtime`
/// neighbour, and that the stored callable still honors `$real_usage`.
#[test]
fn test_first_class_callable_memory_get_usage() {
    let out = compile_and_run(
        r#"<?php
$m = memory_get_usage(...);
$p = memory_get_peak_usage(...);
echo ($m(false) > 0 && $p(false) >= $m(false) - 4096) ? "y" : "n";
"#,
    );
    assert_eq!(out, "y");
}

/// Verifies `function_exists()` returns `true` for the procedural date/time aliases that the
/// name resolver rewrites into OOP/built-in expressions (e.g. `date_create`, `idate`,
/// `gmstrftime`). PHP's introspection must recognize the same surface that the resolver sees.
///
/// The aliases live in the global namespace only, so a QUALIFIED spelling is `false`: reference
/// PHP 8.5.6 prints `bool(false)` for `function_exists('\\foo\\bar\\idate')` and `bool(true)`
/// for `function_exists('\\date_create')` (a single leading separator is accepted). An earlier
/// revision of this test asserted `true` for the qualified form, mirroring the resolver's
/// last-namespace-segment rewrite rule; that spelling is now `false` on both the literal and the
/// dynamic `function_exists($name)` path, which is what PHP reports.
#[test]
fn test_function_exists_date_procedural_aliases() {
    let out = compile_and_run(
        r#"<?php
echo function_exists("date_create") ? "1" : "0";
echo function_exists("date_create_immutable") ? "1" : "0";
echo function_exists("date_create_from_format") ? "1" : "0";
echo function_exists("date_create_immutable_from_format") ? "1" : "0";
echo function_exists("date_diff") ? "1" : "0";
echo function_exists("date_format") ? "1" : "0";
echo function_exists("date_add") ? "1" : "0";
echo function_exists("date_sub") ? "1" : "0";
echo function_exists("date_modify") ? "1" : "0";
echo function_exists("date_timestamp_get") ? "1" : "0";
echo function_exists("date_timestamp_set") ? "1" : "0";
echo function_exists("date_timezone_get") ? "1" : "0";
echo function_exists("date_timezone_set") ? "1" : "0";
echo function_exists("date_offset_get") ? "1" : "0";
echo function_exists("date_date_set") ? "1" : "0";
echo function_exists("date_isodate_set") ? "1" : "0";
echo function_exists("date_time_set") ? "1" : "0";
echo function_exists("date_interval_format") ? "1" : "0";
echo function_exists("date_interval_create_from_date_string") ? "1" : "0";
echo function_exists("date_parse") ? "1" : "0";
echo function_exists("date_parse_from_format") ? "1" : "0";
echo function_exists("date_get_last_errors") ? "1" : "0";
echo function_exists("idate") ? "1" : "0";
echo function_exists("gettimeofday") ? "1" : "0";
echo function_exists("strftime") ? "1" : "0";
echo function_exists("gmstrftime") ? "1" : "0";
echo function_exists("timezone_open") ? "1" : "0";
echo function_exists("timezone_identifiers_list") ? "1" : "0";
echo function_exists("timezone_name_get") ? "1" : "0";
echo function_exists("timezone_offset_get") ? "1" : "0";
echo function_exists("Date_Create") ? "1" : "0";
echo function_exists("IDATE") ? "1" : "0";
echo function_exists("\\date_create") ? "1" : "0";
echo function_exists("\\foo\\bar\\idate") ? "1" : "0";
echo function_exists("does_not_exist_alias_xyz") ? "1" : "0";
"#,
    );
    // 33 recognized spellings, then the qualified `\foo\bar\idate` and the unknown name, both false.
    assert_eq!(out, "1".repeat(33) + "00");
}

/// Verifies `mktime`/`gmmktime` accept PHP 8.0+'s optional arguments: omitted trailing components
/// default to the current time's value (year for a 5-arg call; everything but the hour for a 1-arg
/// call), while the 6-arg form stays deterministic. `function_exists` still recognizes both as
/// procedural aliases (they desugar to `__elephc_mktime_raw`/`__elephc_gmmktime_raw`).
#[test]
fn test_mktime_optional_args() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
// 6-arg form: unchanged deterministic timestamp.
echo date("Y-m-d H:i:s", mktime(12, 30, 45, 6, 15, 2024)), "|";
// 5-arg form (year omitted): month/day kept, year defaults to the current year.
$ts = mktime(0, 0, 0, 3, 15);
echo date("m-d", $ts), "|", (idate("Y", $ts) === idate("Y") ? "same-year" : "diff"), "|";
// 1-arg form (only hour): hour kept, the rest default to the current time.
echo idate("G", mktime(12)) === 12 ? "h12" : "x", "|";
// function_exists still sees the procedural aliases.
echo function_exists("mktime") ? "1" : "0", function_exists("gmmktime") ? "1" : "0";
"#,
    );
    assert_eq!(out, "2024-06-15 12:30:45|03-15|same-year|h12|11");
}

/// Verifies POSIX shell quoting wraps the argument and escapes embedded single quotes.
#[test]
fn test_escapeshellarg_compatibility_helper() {
    let out = compile_and_run(r#"<?php echo escapeshellarg("a'b c");"#);
    assert_eq!(out, "'a'\\''b c'");
}

/// Verifies unsupported process-title mutation is represented by PHP's boolean failure result.
#[test]
fn test_cli_set_process_title_compatibility_helper() {
    let out = compile_and_run(
        r#"<?php echo cli_set_process_title("elephc-test") ? "changed" : "unsupported";"#,
    );
    assert_eq!(out, "unsupported");
}

/// The ext/proctitle spelling follows the same unsupported-but-safe compatibility result.
#[test]
fn test_setproctitle_compatibility_alias() {
    let out = compile_and_run(
        r#"<?php echo setproctitle("elephc-test") ? "changed" : "unsupported";"#,
    );
    assert_eq!(out, "unsupported");
}

/// Verifies `unpack()` accepts a runtime string stored behind a gradual `Mixed` result.
#[test]
fn test_unpack_repeated_integer_sequence_from_mixed_string() {
    let out = compile_and_run(
        r#"<?php
function binary_address(mixed $address): mixed {
    return $address;
}
$words = unpack('n*', binary_address("\x00\x01\x00\x02"));
echo count($words), ':', $words[2];
"#,
    );
    assert_eq!(out, "2:2");
}

/// Verifies `preg_grep()` preserves original numeric keys while selecting matching strings.
#[test]
fn test_preg_grep_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$values = ["apple", "banana", "apricot"];
$matches = preg_grep('/^a/', $values);
foreach ($matches as $key => $value) {
    echo $key . ':' . $value . ';';
}
"#,
    );
    assert_eq!(out, "0:apple;2:apricot;");
}

/// Verifies `PREG_GREP_INVERT` keeps only values that do not match the pattern.
#[test]
fn test_preg_grep_invert() {
    let out = compile_and_run(
        r#"<?php
$values = ["apple", "banana", "apricot"];
$matches = preg_grep('/^a/', $values, PREG_GREP_INVERT);
foreach ($matches as $key => $value) {
    echo $key . ':' . $value . ';';
}
"#,
    );
    assert_eq!(out, "1:banana;");
}

/// Verifies supported `filter_var()` validation covers boolean, integer, and IP success/failure paths.
#[test]
fn test_filter_var_validation_compatibility() {
    let out = compile_and_run(
        r#"<?php
echo filter_var("yes", FILTER_VALIDATE_BOOLEAN) ? "T" : "F";
echo filter_var("no", FILTER_VALIDATE_BOOLEAN) ? "T" : "F";
echo "|", filter_var("42", FILTER_VALIDATE_INT);
echo "|", filter_var("not-an-int", FILTER_VALIDATE_INT) === false ? "invalid" : "valid";
echo "|", filter_var("127.0.0.1", FILTER_VALIDATE_IP);
echo "|", filter_var("999.0.0.1", FILTER_VALIDATE_IP) === false ? "invalid" : "valid";
"#,
    );
    assert_eq!(out, "TF|42|invalid|127.0.0.1|invalid");
}

/// Verifies `filter_var()` with a RUNTIME `$filter`, through both dynamic-helper routes.
///
/// A non-constant `$filter` cannot pick a per-filter builtin at compile time, so the lowering
/// routes the call to a `__elephc_filter_var_dyn*` prelude helper. Both are named only by that
/// lowering, never by PHP, so declaration pruning erased their bodies while the call survived and
/// every such call died with `Call to undefined function __elephc_filter_var_dyn()`. The flags
/// inside an array `$options` are honoured too: reading them through a `mixed` seam used to be
/// refused with a loud warning, which Symfony logged three times per request.
#[test]
fn test_filter_var_runtime_filter_honours_array_options() {
    let out = compile_and_run(
        r#"<?php
function optionsOf(bool $asArray): mixed
{
    return $asArray ? ['flags' => FILTER_NULL_ON_FAILURE] : FILTER_NULL_ON_FAILURE;
}

$filter = FILTER_VALIDATE_INT;
$ip = FILTER_VALIDATE_IP;

echo var_export(filter_var('abc', $filter, optionsOf(false)), true), '|';
echo var_export(filter_var('abc', $filter, optionsOf(true)), true), '|';
echo var_export(filter_var('12', $filter, ['flags' => FILTER_NULL_ON_FAILURE]), true), '|';
echo var_export(filter_var('abc', $filter, []), true), '|';
echo var_export(filter_var('10.0.0.1', $ip, ['flags' => FILTER_FLAG_IPV6]), true), '|';
echo var_export(filter_var('10.0.0.1', $ip, ['flags' => FILTER_FLAG_IPV4]), true);
"#,
    );
    assert_eq!(out, "NULL|NULL|12|false|false|'10.0.0.1'");
}

/// Verifies `set_time_limit()` answers the `true` php answers for every argument, including the
/// `0` Symfony's runtime bootstrap passes, a positive limit, a negative one, and both integer
/// extremes. `php` 8.5.10 CLI returns `bool(true)` for all of these; no argument was found that
/// makes it return `false`.
///
/// The value is DISCARDED on purpose: elephc has no execution-time interrupt to arm, so a
/// positive limit is a documented no-op (see `src/builtins/system/set_time_limit.rs`). What must
/// not regress is the return value and the fact that the call compiles at all.
#[test]
fn test_set_time_limit_returns_true_for_every_argument() {
    let out = compile_and_run(
        r#"<?php
function stl($s) { return set_time_limit($s); }
echo var_export(set_time_limit(0), true), "|",
     var_export(set_time_limit(30), true), "|",
     var_export(stl(-1), true), "|",
     var_export(stl(PHP_INT_MAX), true), "|",
     var_export(stl(PHP_INT_MIN), true), "|",
     var_export(stl(true), true), "|",
     var_export(stl("5"), true);
"#,
    );
    assert_eq!(out, "true|true|true|true|true|true|true");
}

/// Verifies `set_time_limit()` still EVALUATES its argument even though the value is discarded,
/// that the result is a real `true` (not a truthy placeholder) under `===`, and that the name
/// resolves case-insensitively, through the root namespace, and by named argument.
/// `php` 8.5.10 prints `2|yes|true|true|true|true`.
#[test]
fn test_set_time_limit_evaluates_its_argument_and_yields_a_strict_true() {
    let out = compile_and_run(
        r#"<?php
function bump(&$n) { $n++; return 0; }
$hits = 0;
set_time_limit(bump($hits));
set_time_limit(bump($hits));
echo $hits, "|",
     (set_time_limit(0) ? "yes" : "no"), "|",
     var_export(set_time_limit(0) === true, true), "|",
     var_export(SET_TIME_LIMIT(0), true), "|",
     var_export(\set_time_limit(0), true), "|",
     var_export(set_time_limit(seconds: 0), true);
"#,
    );
    assert_eq!(out, "2|yes|true|true|true|true");
}

/// Verifies `strtotime()` accepts a keyword followed by a signed offset (`now - 7200 seconds`,
/// `tomorrow - 1 hour`) and still refuses trailing junk after a keyword. php 8.5 answers each
/// offset from the base; the keyword-plus-offset forms returned false, which broke Carbon's
/// `now - N seconds` (Laravel's session garbage-collection lottery).
#[test]
fn test_strtotime_keyword_followed_by_signed_offset_matches_php() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set('UTC');
$base = 1767268800;
foreach (['now - 7200 seconds', 'now -7200 seconds', 'now + 1 day', 'tomorrow - 1 hour', 'yesterday + 2 hours', 'now junk', 'now -'] as $s) {
    $t = strtotime($s, $base);
    echo $s, ' => ', $t === false ? 'false' : ($t - $base), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "now - 7200 seconds => -7200\nnow -7200 seconds => -7200\nnow + 1 day => 86400\ntomorrow - 1 hour => 39600\nyesterday + 2 hours => -122400\nnow junk => false\nnow - => false\n"
    );
}

/// Verifies `strtotime()` composes the forms php lets a sentence combine: the 12-hour clock
/// (`9am`, `9:30 pm`, `12am`), a keyword or weekday followed by a time of day (`tomorrow 9am`,
/// `friday noon`), and two keywords in either order (`noon tomorrow`, `tomorrow noon`), the later
/// keyword resetting what the earlier one set, with a trailing offset still applied last. Every
/// expected value is php 8.5's answer from the same base (a Tuesday); out-of-range clock times and
/// trailing junk are refused. Carbon's `Carbon::parse('tomorrow 9am')` and
/// `strtotime('noon tomorrow')` were `false` here.
#[test]
fn test_strtotime_keyword_time_of_day_and_meridiem_forms_match_php() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set('UTC');
$base = 1700000000;
foreach ([
    '9am',
    '9:30am',
    '9 am',
    '9:30 pm',
    '12am',
    '12pm',
    '12:30 PM',
    '1PM',
    '11:59:59 pm',
    'tomorrow 9am',
    'tomorrow 14:30:15',
    'tomorrow 12AM',
    'Tomorrow NOON',
    'TODAY 9AM',
    'noon tomorrow',
    'tomorrow noon',
    'midnight tomorrow',
    'tomorrow midnight',
    'yesterday noon',
    'noon yesterday',
    'midnight yesterday',
    'yesterday 6pm',
    'today 5:15pm',
    'now noon',
    'noon now',
    'today noon',
    'noon today',
    'noon tomorrow +1 day',
    'tomorrow noon +1 hour',
    'noon + 1 hour',
    'monday noon',
    'next monday noon',
    'friday noon',
    'next friday 6pm',
    'last friday 3pm',
    'this friday 9:15am',
    ' tomorrow  noon ',
    'noon  tomorrow',
    '13pm',
    '0am',
    '9:61am',
    '9:30:61pm',
    'tomorrow 13pm',
    '9amx',
    '9 amm',
    'tomorrow junk',
    'noon junk',
    'AM',
] as $s) {
    $t = strtotime($s, $base);
    echo $s, ' => ', $t === false ? 'false' : $t, "\n";
}
"#,
    );
    assert_eq!(
        out,
        "9am => 1699952400\n9:30am => 1699954200\n9 am => 1699952400\n9:30 pm => 1699997400\n12am => 1699920000\n12pm => 1699963200\n12:30 PM => 1699965000\n1PM => 1699966800\n11:59:59 pm => 1700006399\ntomorrow 9am => 1700038800\ntomorrow 14:30:15 => 1700058615\ntomorrow 12AM => 1700006400\nTomorrow NOON => 1700049600\nTODAY 9AM => 1699952400\nnoon tomorrow => 1700006400\ntomorrow noon => 1700049600\nmidnight tomorrow => 1700006400\ntomorrow midnight => 1700006400\nyesterday noon => 1699876800\nnoon yesterday => 1699833600\nmidnight yesterday => 1699833600\nyesterday 6pm => 1699898400\ntoday 5:15pm => 1699982100\nnow noon => 1699963200\nnoon now => 1699963200\ntoday noon => 1699963200\nnoon today => 1699920000\nnoon tomorrow +1 day => 1700092800\ntomorrow noon +1 hour => 1700053200\nnoon + 1 hour => 1699966800\nmonday noon => 1700481600\nnext monday noon => 1700481600\nfriday noon => 1700222400\nnext friday 6pm => 1700244000\nlast friday 3pm => 1699628400\nthis friday 9:15am => 1700212500\n tomorrow  noon  => 1700049600\nnoon  tomorrow => 1700006400\n13pm => false\n0am => false\n9:61am => false\n9:30:61pm => false\ntomorrow 13pm => false\n9amx => false\n9 amm => false\ntomorrow junk => false\nnoon junk => false\nAM => false\n"
    );
}

/// Verifies `strtotime()` composes the longer sentences php accepts: a keyword followed by a second
/// keyword (`tomorrow tomorrow` is one day, the later relative day replaces the earlier), a time of
/// day with a trailing signed offset (`tomorrow 14:30 +2 days`, `14:30 +2 days`), the `first/last day
/// of ...` phrases with `noon`/`midnight`, a weekday after `noon`/`midnight`/`tomorrow`, a keyword
/// followed by an unsigned offset (`tomorrow 2 days`) or by an absolute date (`tomorrow 1 april`,
/// where php adds the relative day to the date), and the year-less textual dates `1 april` and
/// `april 1`, which take the clock's own year. Every expected value is php 8.5's answer from the
/// same base (a Tuesday); text php refuses (`10:00 11:00`, `14:30 junk`) stays `false`.
#[test]
fn test_strtotime_longer_keyword_time_offset_and_date_sentences_match_php() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set('UTC');
$base = 1700000000;
foreach ([
    'tomorrow tomorrow',
    'yesterday yesterday',
    'tomorrow yesterday',
    'tomorrow 14:30 +2 days',
    'tomorrow 14:30 -1 hour',
    'yesterday 14:30 +2 days',
    'today 14:30 +90 minutes',
    '14:30 +2 days',
    '14:30:15 +1 hour',
    'friday 14:30 +1 week',
    'first day of next month noon',
    'last day of this month noon',
    'last day of next month noon',
    'first day of next month midnight',
    'first day of next month 10:00',
    'last monday of next month noon',
    'noon friday',
    'midnight friday',
    'now friday',
    'tomorrow friday',
    'yesterday friday',
    'tomorrow 1 april',
    'yesterday 1 april',
    'tomorrow april 1',
    'tomorrow 1 april 2024',
    'tomorrow 2023-04-01',
    'tomorrow 4/1/2023',
    'tomorrow 2 days',
    'tomorrow 1 hour',
    'yesterday 3 weeks',
    '1 april',
    'april 1',
    'april 1 2024',
    '5 august',
    'august 5',
    '1 apr 2024',
    '14:30 junk',
    '10:00 11:00',
    'first day of next month junk',
    'tomorrow 2 apples',
    'tomorrow nothing',
    'noon tomorrow',
    'tomorrow noon',
    'tomorrow 9am',
] as $s) {
    $t = strtotime($s, $base);
    echo $s, ' => ', $t === false ? 'false' : $t, "\n";
}
"#,
    );
    assert_eq!(
        out,
        "tomorrow tomorrow => 1700006400\nyesterday yesterday => 1699833600\ntomorrow yesterday => 1699833600\ntomorrow 14:30 +2 days => 1700231400\ntomorrow 14:30 -1 hour => 1700055000\nyesterday 14:30 +2 days => 1700058600\ntoday 14:30 +90 minutes => 1699977600\n14:30 +2 days => 1700145000\n14:30:15 +1 hour => 1699975815\nfriday 14:30 +1 week => 1700836200\nfirst day of next month noon => 1701432000\nlast day of this month noon => 1701345600\nlast day of next month noon => 1704024000\nfirst day of next month midnight => 1701388800\nfirst day of next month 10:00 => 1701424800\nlast monday of next month noon => 1703505600\nnoon friday => 1700179200\nmidnight friday => 1700179200\nnow friday => 1700179200\ntomorrow friday => 1700265600\nyesterday friday => 1700092800\ntomorrow 1 april => 1680393600\nyesterday 1 april => 1680220800\ntomorrow april 1 => 1680393600\ntomorrow 1 april 2024 => 1712016000\ntomorrow 2023-04-01 => 1680393600\ntomorrow 4/1/2023 => 1680393600\ntomorrow 2 days => 1700179200\ntomorrow 1 hour => 1700010000\nyesterday 3 weeks => 1701648000\n1 april => 1680307200\napril 1 => 1680307200\napril 1 2024 => 1711929600\n5 august => 1691193600\naugust 5 => 1691193600\n1 apr 2024 => 1711929600\n14:30 junk => false\n10:00 11:00 => false\nfirst day of next month junk => false\ntomorrow 2 apples => false\ntomorrow nothing => false\nnoon tomorrow => 1700006400\ntomorrow noon => 1700049600\ntomorrow 9am => 1700038800\n"
    );
}

/// A user's namespaced `settype()` / `highlight_string()` keeps winning over the builtin helpers
/// the literal-format pass routes the global functions to. Host PHP 8.5.
#[test]
fn test_namespaced_user_settype_and_highlight_string_are_not_hijacked() {
    let out = compile_and_run(
        r#"<?php
namespace App;
function settype($a, $b) { echo "mine-settype\n"; return true; }
function highlight_string($code, $return = false) { return "mine-highlight"; }
$v = "1";
settype($v, "int");
var_dump($v);
echo highlight_string('<?php 1;', true), "\n";
"#,
    );
    assert_eq!(out, "mine-settype\nstring(1) \"1\"\nmine-highlight\n");
}

/// intl's `Locale` default follows ICU's POSIX resolution, as php reads it with an empty
/// `intl.default_locale`: `LC_ALL` first, codeset dropped, modifier appended upper-cased, `C` and
/// `POSIX` meaning `en_US_POSIX`; `setDefault()` replaces it and `setDefault('')` restores it.
/// Without the class Symfony took its no-intl branches (`TranslatorTrait::getLocale()` answered
/// `en`, `bin/console about` printed `n/a`) where php answers `en_US_POSIX`. Host PHP 8.5.
#[test]
fn test_locale_default_follows_the_posix_environment() {
    // The autoloader prints any class it is asked for: the prelude once called `self::` as a class
    // named "self", which only an application with an autoloader (Symfony's) noticed.
    let source = r#"<?php
spl_autoload_register(function (string $class): void { echo "[autoload $class]"; });
echo class_exists(\Locale::class, false) ? 'class|' : 'none|', Locale::getDefault(), '|';
var_dump(Locale::setDefault('pt-BR'));
echo Locale::getDefault(), '|';
Locale::setDefault('');
echo Locale::getDefault();
"#;
    let run = |lc_all: &str| {
        compile_and_run_with_env(source, &[("LC_ALL", std::ffi::OsStr::new(lc_all))])
    };
    assert_eq!(run("fr_FR.UTF-8"), "class|fr_FR|bool(true)\npt-BR|fr_FR");
    assert_eq!(run("C.UTF-8"), "class|en_US_POSIX|bool(true)\npt-BR|en_US_POSIX");
    assert_eq!(run("sr_RS.UTF-8@latin"), "class|sr_RS_LATIN|bool(true)\npt-BR|sr_RS_LATIN");
    // ICU joins a modifier to a country-less id with two underscores (php 8.5.10 measured).
    assert_eq!(run("sr@latin"), "class|sr__LATIN|bool(true)\npt-BR|sr__LATIN");
}

// --- Locale ---

/// PHP's canonical C and POSIX locales are accepted and reported back unchanged.
#[test]
fn test_setlocale_accepts_c_and_posix() {
    let out = compile_and_run(
        r#"<?php
var_dump(setlocale(LC_ALL, 'C'));
var_dump(setlocale(LC_ALL, 'POSIX'));
"#,
    );
    // glibc reports the POSIX alias as its canonical "C" name; Darwin reports "POSIX".
    assert!(
        out == "string(1) \"C\"\nstring(5) \"POSIX\"\n"
            || out == "string(1) \"C\"\nstring(1) \"C\"\n",
        "setlocale(POSIX) must preserve the platform's canonical name: {out:?}"
    );
}

/// Additional locale arguments are tried left to right; unsupported names report false.
#[test]
fn test_setlocale_tries_variadic_locales_and_rejects_unknowns() {
    let out = compile_and_run(
        r#"<?php
var_dump(setlocale(LC_ALL, 'bogus', 'C'));
var_dump(setlocale(LC_ALL, 'bogus'));
var_dump(setlocale(999, 'C'));
var_dump(setlocale(LC_CTYPE, 'C'));
"#,
    );
    assert_eq!(
        out,
        "string(1) \"C\"\nbool(false)\nbool(false)\nstring(1) \"C\"\n"
    );
}

/// Every locale category constant is registered for the compiled target.
#[test]
fn test_locale_constants_are_defined() {
    let out = compile_and_run(
        r#"<?php
echo defined('LC_ALL') ? '1' : '0';
echo defined('LC_COLLATE') ? '1' : '0';
echo defined('LC_CTYPE') ? '1' : '0';
echo defined('LC_MESSAGES') ? '1' : '0';
echo defined('LC_MONETARY') ? '1' : '0';
echo defined('LC_NUMERIC') ? '1' : '0';
echo defined('LC_TIME') ? '1' : '0';
"#,
    );
    assert_eq!(out, "1111111");
}

/// `phpinfo()` renders the compile-time version, loaded modules, directives and environment.
#[test]
fn test_phpinfo_reports_full_compile_time_table() {
    let out = compile_and_run(
        r#"<?php
ob_start(); phpinfo(); $o = ob_get_clean();
foreach ([
    "PHP Version => 8.5.0",
    "Loaded Modules",
    "Core",
    "fileinfo support => enabled",
    "pcre.backtrack_limit => 1000000",
    "ELEPHC_TARGET => ",
    "ELEPHC_SAPI => cli",
] as $needle) {
    echo str_contains($o, $needle) ? "1" : "0";
}
"#,
    );
    assert_eq!(out, "1111111");
}

/// `phpinfo(0)` prints only the page header, as php-src's zero flag selects no section.
#[test]
fn test_phpinfo_zero_flags_prints_only_the_header() {
    let out = compile_and_run(
        r#"<?php
ob_start(); phpinfo(0); $o = ob_get_clean();
echo strlen($o), "|", trim($o), "\n";
"#,
    );
    assert_eq!(out, "10|phpinfo()\n");
}

/// The rendered version follows the selected `--php-version` profile.
#[test]
fn test_phpinfo_reports_selected_php_profile() {
    let out = compile_and_run_with_php_version(
        r#"<?php
ob_start(); phpinfo(); $o = ob_get_clean();
echo str_contains($o, "PHP Version => 8.4.0") ? "8.4" : "bad";
"#,
        elephc::php_version::PhpVersion::Php84,
    );
    assert_eq!(out, "8.4");
}

/// Compile-time `--ini` overrides replace the rendered directive defaults.
#[test]
fn test_phpinfo_reports_ini_overrides() {
    struct IniRestore;
    impl Drop for IniRestore {
        /// Clears the per-thread overrides even when the assertion fails.
        fn drop(&mut self) {
            elephc::codegen::set_ini_overrides(Vec::new());
        }
    }
    elephc::codegen::set_ini_overrides(vec![
        ("display_errors".to_string(), "0".to_string()),
        ("html_errors".to_string(), "1".to_string()),
        ("date.timezone".to_string(), "Europe/Paris".to_string()),
    ]);
    let _restore = IniRestore;
    let out = compile_and_run(
        r#"<?php
ob_start(); phpinfo(); $o = ob_get_clean();
echo str_contains($o, "display_errors => Off") ? "1" : "0";
echo str_contains($o, "html_errors => On") ? "1" : "0";
echo str_contains($o, "date.timezone => Europe/Paris") ? "1" : "0";
"#,
    );
    assert_eq!(out, "111");
}

/// `phpinfo(INFO_MODULES)` reports fileinfo from the compiler-shipped AOT surface, matching
/// `extension_loaded('fileinfo')`; the eval interpreter keeps its own list without it.
#[test]
fn test_phpinfo_reports_fileinfo_support() {
    let out = compile_and_run(
        r#"<?php
ob_start(); phpinfo(8); $output = ob_get_clean();
echo str_contains($output, "fileinfo support => enabled") ? "yes" : "no";
"#,
    );
    assert_eq!(out, "yes");
}

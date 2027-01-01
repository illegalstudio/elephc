//! Purpose:
//! Regression tests for `date()`, `gmdate()`, `getdate()` and `localtime()` over the whole 64-bit
//! timestamp range, including the years that used to crash or print garbage.
//!
//! Called from:
//! - The codegen integration test harness (`tests/codegen_tests_ext.rs`).
//!
//! Key details:
//! - Expected output is what PHP 8.5 prints for the same script (`php -d date.timezone=UTC`).
//! - The UTC fixture pins every format specifier at `PHP_INT_MAX`, `PHP_INT_MIN`, the 9999/10000
//!   boundary and negative years; the zone fixture pins DST/offset resolution beyond libc's range.
//! - PHP's own output at `PHP_INT_MAX`/`PHP_INT_MIN` in a zone other than UTC is timelib overflow
//!   noise, so those rows only require the call to return.

use crate::support::*;

/// Every specifier over extreme, boundary and negative timestamps, plus `getdate()`,
/// `localtime()` and `DateTime::setTimestamp()->format()`, byte for byte against PHP.
///
/// `date('Y', 253402300800)` printed `:000` (a four-digit writer fed 10000), `PHP_INT_MAX` and
/// `PHP_INT_MIN` dereferenced the NULL libc returns for years beyond its `int`, negative
/// timestamps printed as unsigned in `U`, and `date(..., -1)` formatted "now".
#[test]
fn test_date_gmdate_cover_the_whole_timestamp_range_like_php() {
    let out = compile_and_run(
        r#"<?php
$t = [0, 253402299999, 253402300800, 2000000000, -62135596800, -62167219200, -62167219201, 99999999999, 9999999999999, PHP_INT_MAX, PHP_INT_MIN, -1000000000000, -1, 4102444800];
$a = $argc;
foreach ($t as $x) {
  $ts = $x * $a;
  echo $ts, " ", gmdate('Y-m-d H:i:s', $ts), "|", gmdate('y o W z t L N w D l jS F M n a A g G h H B u v e I O P p T Z c r U x X', $ts), "\n";
}
foreach ([PHP_INT_MAX, PHP_INT_MIN, 253402300800, -62167219201, -1, 9999999999999] as $x) {
  $ts = $x * $a;
  echo json_encode(getdate($ts)), "\n";
  echo json_encode(localtime($ts, true)), "\n";
  echo json_encode(localtime($ts)), "\n";
  $d = (new DateTime('@0'))->setTimestamp($ts);
  echo $d->format('Y-m-d H:i:s y o U'), "\n";
}
echo date('Y-m-d H:i:s', -1 * $a), "|", date('U', -1 * $a), "|", date('Y', null) === date('Y') ? "now" : "BAD", "\n";
"#,
    );
    assert_eq!(
        out,
        r#"0 1970-01-01 00:00:00|70 1970 01 0 31 0 4 4 Thu Thursday 1st January Jan 1 am AM 12 0 12 00 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 1970-01-01T00:00:00+00:00 Thu, 01 Jan 1970 00:00:00 +0000 0 1970 +1970
253402299999 9999-12-31 23:46:39|99 9999 52 364 31 0 5 5 Fri Friday 31st December Dec 12 pm PM 11 23 11 23 032 000000 000 UTC 0 +0000 +00:00 Z GMT 0 9999-12-31T23:46:39+00:00 Fri, 31 Dec 9999 23:46:39 +0000 253402299999 9999 +9999
253402300800 10000-01-01 00:00:00|00 9999 52 0 31 1 6 6 Sat Saturday 1st January Jan 1 am AM 12 0 12 00 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 10000-01-01T00:00:00+00:00 Sat, 01 Jan 10000 00:00:00 +0000 253402300800 +10000 +10000
2000000000 2033-05-18 03:33:20|33 2033 20 137 31 0 3 3 Wed Wednesday 18th May May 5 am AM 3 3 03 03 189 000000 000 UTC 0 +0000 +00:00 Z GMT 0 2033-05-18T03:33:20+00:00 Wed, 18 May 2033 03:33:20 +0000 2000000000 2033 +2033
-62135596800 0001-01-01 00:00:00|01 1 01 0 31 0 1 1 Mon Monday 1st January Jan 1 am AM 12 0 12 00 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 0001-01-01T00:00:00+00:00 Mon, 01 Jan 0001 00:00:00 +0000 -62135596800 0001 +0001
-62167219200 0000-01-01 00:00:00|00 -1 52 0 31 1 6 6 Sat Saturday 1st January Jan 1 am AM 12 0 12 00 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 0000-01-01T00:00:00+00:00 Sat, 01 Jan 0000 00:00:00 +0000 -62167219200 0000 +0000
-62167219201 -0001-12-31 23:59:59|-1 -1 52 364 31 0 5 5 Fri Friday 31st December Dec 12 pm PM 11 23 11 23 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 -001-12-31T23:59:59+00:00 Fri, 31 Dec -001 23:59:59 +0000 -62167219201 -0001 -0001
99999999999 5138-11-16 09:46:39|38 5138 46 319 30 0 3 3 Wed Wednesday 16th November Nov 11 am AM 9 9 09 09 449 000000 000 UTC 0 +0000 +00:00 Z GMT 0 5138-11-16T09:46:39+00:00 Wed, 16 Nov 5138 09:46:39 +0000 99999999999 5138 +5138
9999999999999 318857-05-20 17:46:39|57 318857 20 139 31 0 7 0 Sun Sunday 20th May May 5 pm PM 5 17 05 17 782 000000 000 UTC 0 +0000 +00:00 Z GMT 0 318857-05-20T17:46:39+00:00 Sun, 20 May 318857 17:46:39 +0000 9999999999999 +318857 +318857
9223372036854775807 292277026596-12-04 15:30:07|96 292277026596 48 338 31 1 7 0 Sun Sunday 4th December Dec 12 pm PM 3 15 03 15 687 000000 000 UTC 0 +0000 +00:00 Z GMT 0 292277026596-12-04T15:30:07+00:00 Sun, 04 Dec 292277026596 15:30:07 +0000 9223372036854775807 +292277026596 +292277026596
-9223372036854775808 -292277022657-01-27 08:29:52|-57 -292277022657 04 26 31 0 7 0 Sun Sunday 27th January Jan 1 am AM 8 8 08 08 395 000000 000 UTC 0 +0000 +00:00 Z GMT 0 -292277022657-01-27T08:29:52+00:00 Sun, 27 Jan -292277022657 08:29:52 +0000 -9223372036854775808 -292277022657 -292277022657
-1000000000000 -29719-04-05 22:13:20|-19 -29719 14 94 30 0 2 2 Tue Tuesday 5th April Apr 4 pm PM 10 22 10 22 967 000000 000 UTC 0 +0000 +00:00 Z GMT 0 -29719-04-05T22:13:20+00:00 Tue, 05 Apr -29719 22:13:20 +0000 -1000000000000 -29719 -29719
-1 1969-12-31 23:59:59|69 1970 01 364 31 0 3 3 Wed Wednesday 31st December Dec 12 pm PM 11 23 11 23 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 1969-12-31T23:59:59+00:00 Wed, 31 Dec 1969 23:59:59 +0000 -1 1969 +1969
4102444800 2100-01-01 00:00:00|00 2099 53 0 31 0 5 5 Fri Friday 1st January Jan 1 am AM 12 0 12 00 041 000000 000 UTC 0 +0000 +00:00 Z GMT 0 2100-01-01T00:00:00+00:00 Fri, 01 Jan 2100 00:00:00 +0000 4102444800 2100 +2100
{"seconds":7,"minutes":30,"hours":15,"mday":4,"wday":0,"mon":12,"year":292277026596,"yday":338,"weekday":"Sunday","month":"December","0":9223372036854775807}
{"tm_sec":7,"tm_min":30,"tm_hour":15,"tm_mday":4,"tm_mon":11,"tm_year":292277024696,"tm_wday":0,"tm_yday":338,"tm_isdst":0}
[7,30,15,4,11,292277024696,0,338,0]
292277026596-12-04 15:30:07 96 292277026596 9223372036854775807
{"seconds":52,"minutes":29,"hours":8,"mday":27,"wday":0,"mon":1,"year":-292277022657,"yday":26,"weekday":"Sunday","month":"January","0":-9223372036854775808}
{"tm_sec":52,"tm_min":29,"tm_hour":8,"tm_mday":27,"tm_mon":0,"tm_year":-292277024557,"tm_wday":0,"tm_yday":26,"tm_isdst":0}
[52,29,8,27,0,-292277024557,0,26,0]
-292277022657-01-27 08:29:52 -57 -292277022657 -9223372036854775808
{"seconds":0,"minutes":0,"hours":0,"mday":1,"wday":6,"mon":1,"year":10000,"yday":0,"weekday":"Saturday","month":"January","0":253402300800}
{"tm_sec":0,"tm_min":0,"tm_hour":0,"tm_mday":1,"tm_mon":0,"tm_year":8100,"tm_wday":6,"tm_yday":0,"tm_isdst":0}
[0,0,0,1,0,8100,6,0,0]
10000-01-01 00:00:00 00 9999 253402300800
{"seconds":59,"minutes":59,"hours":23,"mday":31,"wday":5,"mon":12,"year":-1,"yday":364,"weekday":"Friday","month":"December","0":-62167219201}
{"tm_sec":59,"tm_min":59,"tm_hour":23,"tm_mday":31,"tm_mon":11,"tm_year":-1901,"tm_wday":5,"tm_yday":364,"tm_isdst":0}
[59,59,23,31,11,-1901,5,364,0]
-0001-12-31 23:59:59 -1 -1 -62167219201
{"seconds":59,"minutes":59,"hours":23,"mday":31,"wday":3,"mon":12,"year":1969,"yday":364,"weekday":"Wednesday","month":"December","0":-1}
{"tm_sec":59,"tm_min":59,"tm_hour":23,"tm_mday":31,"tm_mon":11,"tm_year":69,"tm_wday":3,"tm_yday":364,"tm_isdst":0}
[59,59,23,31,11,69,3,364,0]
1969-12-31 23:59:59 69 1970 -1
{"seconds":39,"minutes":46,"hours":17,"mday":20,"wday":0,"mon":5,"year":318857,"yday":139,"weekday":"Sunday","month":"May","0":9999999999999}
{"tm_sec":39,"tm_min":46,"tm_hour":17,"tm_mday":20,"tm_mon":4,"tm_year":316957,"tm_wday":0,"tm_yday":139,"tm_isdst":0}
[39,46,17,20,4,316957,0,139,0]
318857-05-20 17:46:39 57 318857 9999999999999
1969-12-31 23:59:59|-1|now
"#
    );
}

/// Local-time offsets, DST and zone names beyond libc's year range, in three zones.
///
/// libc cannot decompose a timestamp past year 2^31, and PHP can; the offset is borrowed from the
/// same calendar date in an equivalent year (the Gregorian calendar repeats every 400 years).
#[test]
fn test_date_local_zone_beyond_libc_range_matches_php() {
    let out = compile_and_run(
        r#"<?php
$zones = ["Europe/Paris", "America/New_York", "Asia/Kolkata"];
$stamps = [253402300800, 9999999999999, 7000000000000, 7010000000000, 1700000000, 1720000000, -1];
foreach ($zones as $z) {
  date_default_timezone_set($z);
  echo "== ", $z, "\n";
  foreach ($stamps as $x) {
    $t = $x * $argc;
    echo date('Y-m-d H:i:s T e I O P Z U c', $t), "\n";
  }
  // the extremes only have to be total: PHP itself overflows there for zones other than UTC
  echo strlen(date('Y-m-d H:i:s T', PHP_INT_MAX * $argc)) > 10 ? "max-ok" : "max-bad", " ";
  echo strlen(date('Y-m-d H:i:s T', PHP_INT_MIN * $argc)) > 10 ? "min-ok" : "min-bad", " ";
  echo count(getdate(PHP_INT_MAX * $argc)), " ", count(localtime(PHP_INT_MIN * $argc)), "\n";
}
"#,
    );
    assert_eq!(
        out,
        r#"== Europe/Paris
10000-01-01 01:00:00 CET Europe/Paris 0 +0100 +01:00 3600 253402300800 10000-01-01T01:00:00+01:00
318857-05-20 19:46:39 CEST Europe/Paris 1 +0200 +02:00 7200 9999999999999 318857-05-20T19:46:39+02:00
223791-03-03 13:26:40 CET Europe/Paris 0 +0100 +01:00 3600 7000000000000 223791-03-03T13:26:40+01:00
224108-01-22 07:13:20 CET Europe/Paris 0 +0100 +01:00 3600 7010000000000 224108-01-22T07:13:20+01:00
2023-11-14 23:13:20 CET Europe/Paris 0 +0100 +01:00 3600 1700000000 2023-11-14T23:13:20+01:00
2024-07-03 11:46:40 CEST Europe/Paris 1 +0200 +02:00 7200 1720000000 2024-07-03T11:46:40+02:00
1970-01-01 00:59:59 CET Europe/Paris 0 +0100 +01:00 3600 -1 1970-01-01T00:59:59+01:00
max-ok min-ok 11 9
== America/New_York
9999-12-31 19:00:00 EST America/New_York 0 -0500 -05:00 -18000 253402300800 9999-12-31T19:00:00-05:00
318857-05-20 13:46:39 EDT America/New_York 1 -0400 -04:00 -14400 9999999999999 318857-05-20T13:46:39-04:00
223791-03-03 07:26:40 EST America/New_York 0 -0500 -05:00 -18000 7000000000000 223791-03-03T07:26:40-05:00
224108-01-22 01:13:20 EST America/New_York 0 -0500 -05:00 -18000 7010000000000 224108-01-22T01:13:20-05:00
2023-11-14 17:13:20 EST America/New_York 0 -0500 -05:00 -18000 1700000000 2023-11-14T17:13:20-05:00
2024-07-03 05:46:40 EDT America/New_York 1 -0400 -04:00 -14400 1720000000 2024-07-03T05:46:40-04:00
1969-12-31 18:59:59 EST America/New_York 0 -0500 -05:00 -18000 -1 1969-12-31T18:59:59-05:00
max-ok min-ok 11 9
== Asia/Kolkata
10000-01-01 05:30:00 IST Asia/Kolkata 0 +0530 +05:30 19800 253402300800 10000-01-01T05:30:00+05:30
318857-05-20 23:16:39 IST Asia/Kolkata 0 +0530 +05:30 19800 9999999999999 318857-05-20T23:16:39+05:30
223791-03-03 17:56:40 IST Asia/Kolkata 0 +0530 +05:30 19800 7000000000000 223791-03-03T17:56:40+05:30
224108-01-22 11:43:20 IST Asia/Kolkata 0 +0530 +05:30 19800 7010000000000 224108-01-22T11:43:20+05:30
2023-11-15 03:43:20 IST Asia/Kolkata 0 +0530 +05:30 19800 1700000000 2023-11-15T03:43:20+05:30
2024-07-03 15:16:40 IST Asia/Kolkata 0 +0530 +05:30 19800 1720000000 2024-07-03T15:16:40+05:30
1970-01-01 05:29:59 IST Asia/Kolkata 0 +0530 +05:30 19800 -1 1970-01-01T05:29:59+05:30
max-ok min-ok 11 9
"#
    );
}

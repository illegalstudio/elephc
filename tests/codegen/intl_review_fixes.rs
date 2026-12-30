//! Purpose:
//! Regression coverage for the confirmed findings of the ext/intl compliance review.
//!
//! Called from:
//! - `cargo test` through the codegen integration harness.
//!
//! Key details:
//! - Non-Intl fixes (literal `str_replace` order, `strtotime` base, `range` folding,
//!   `defined()` membership, `ReflectionClass` constructor visibility, `html_entity_decode`
//!   flags) run without the managed ICU package.
//! - ICU-backed fixtures skip locally when the managed `icu` archive set is missing, matching
//!   the existing Intl corpus harness.
//! - The large-result fixture raises the heap ceiling because the payload is intentionally
//!   above the bridge's 1 MiB fixed buffer.

use crate::support::*;

/// Skips one ICU-backed fixture when the managed package is unavailable on this host.
fn skip_without_intl(name: &str) -> bool {
    if !intl_native::host_supported() {
        return true;
    }
    intl_native::skip(name)
}

/// Verifies a literal `str_replace()` search array applies its entries in source order.
///
/// The optimizer lowers a scalar replacement into nested calls; building them from the back
/// of the array made the last entry run first, so `["a", "ab"]` replaced `ab` before `a`.
#[test]
fn test_review_str_replace_literal_search_array_keeps_source_order() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_replace(["a", "ab"], "x", "ab"));
var_dump(str_replace(["ab", "a"], "x", "ab"));
"#,
    );
    assert_eq!(out, "string(2) \"xb\"\nstring(1) \"x\"\n");
}

/// Verifies `strtotime()` honours the optional base timestamp through both paths.
///
/// `$argc - 1` keeps the base runtime-unknown, while the second call exercises the literal
/// fold that rewrites a trailing zone token into the synthetic `DateTime` helper.
#[test]
fn test_review_strtotime_keeps_base_timestamp() {
    let out = compile_and_run(
        r#"<?php
$base = $argc - 1;
var_dump(strtotime("+1 day UTC", $base));
var_dump(strtotime("+1 day UTC", 0));
var_dump(strtotime("2025-01-01 00:00:00 UTC", $base));
"#,
    );
    assert_eq!(out, "int(86400)\nint(86400)\nint(1735689600)\n");
}

/// Verifies large literal `range()` calls fall back to the runtime instead of inflating the AST.
#[test]
fn test_review_range_literal_cap_preserves_result() {
    let out = compile_and_run(
        r#"<?php
var_dump(count(range(1, 300)));
var_dump(count(range(1, 256)));
var_dump(implode(",", range(1, 3)));
"#,
    );
    assert_eq!(out, "int(300)\nint(256)\nstring(5) \"1,2,3\"\n");
}

/// Verifies `defined()` reports only real Intl constants, including the `LC_*` family.
///
/// The previous prefix check answered true for any `INTL_*`/`IDNA_*`/`LC_*` spelling.
#[test]
fn test_review_defined_uses_exact_intl_constant_membership() {
    let out = compile_and_run(
        r#"<?php
var_dump(defined("INTL_MADE_UP"));
var_dump(defined("INTL_MAX_LOCALE_LEN"));
var_dump(defined("LC_ALL"));
var_dump(defined("LC_MADE_UP"));
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Verifies the `LC_*` constants follow the host libc's target layout.
///
/// ext/standard registers these from the C library macros, so Darwin and glibc
/// number them differently. A hardcoded Darwin table made every Linux target
/// report the wrong category, and `setlocale(LC_ALL, ...)` then selected only
/// `LC_CTYPE`.
#[test]
fn test_review_lc_constants_follow_the_target_layout() {
    let out = compile_and_run(
        r#"<?php
intl_get_error_code();
var_dump(LC_ALL, LC_COLLATE, LC_CTYPE, LC_MONETARY, LC_NUMERIC, LC_TIME, LC_MESSAGES);
"#,
    );
    let expected = if cfg!(target_os = "macos") {
        "int(0)\nint(1)\nint(2)\nint(3)\nint(4)\nint(5)\nint(6)\n"
    } else {
        "int(6)\nint(3)\nint(0)\nint(4)\nint(1)\nint(2)\nint(5)\n"
    };
    assert_eq!(out, expected);
}

/// Verifies an `ini_set("intl.*")` literal alone pulls in the bridge-backed declarations.
#[test]
fn test_review_intl_ini_set_alone_links_the_bridge() {
    let out = compile_and_run(
        r#"<?php
ini_set("intl.use_exceptions", "1");
echo "ok\n";
"#,
    );
    assert_eq!(out, "ok\n");
}

/// Verifies `ini_set("intl.default_locale")` updates the locale Intl objects observe.
#[test]
fn test_review_intl_ini_set_default_locale() {
    if skip_without_intl("test_review_intl_ini_set_default_locale") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(ini_set("intl.default_locale", "fr_FR"));
var_dump(ini_set("intl.default_locale", "de_DE"));
var_dump(locale_get_default());
var_dump(ini_set("intl.use_exceptions", "1"));
var_dump(ini_set("intl.use_exceptions", "0"));
var_dump(ini_set("intl.not_a_setting", "1"));
"#,
    );
    assert_eq!(
        out,
        "string(0) \"\"\nstring(5) \"fr_FR\"\nstring(5) \"de_DE\"\nstring(1) \"0\"\nstring(1) \"1\"\nbool(false)\n"
    );
}

/// Verifies the procedural Collator surface exposes PHP's stub parameter names so named
/// arguments resolve like they do against ext/intl.
#[test]
fn test_review_collator_procedural_named_arguments() {
    if skip_without_intl("test_review_collator_procedural_named_arguments") { return; }
    let out = compile_and_run(
        r#"<?php
$collator = collator_create(locale: "en_US");
var_dump(collator_compare(object: $collator, string1: "a", string2: "b"));
"#,
    );
    assert_eq!(out, "int(-1)\n");
}

/// Pins `FIELD_FIELD_COUNT` to ICU 78's field count: the 23 historic fields plus
/// `UCAL_ORDINAL_MONTH`. The generated `EXPECTF` case only checked an arbitrary
/// integer, so an off-by-one field bound would have passed unnoticed.
#[test]
fn test_review_intl_calendar_field_count_matches_php() {
    if skip_without_intl("test_review_intl_calendar_field_count_matches_php") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(IntlCalendar::FIELD_FIELD_COUNT);
var_dump(IntlGregorianCalendar::FIELD_FIELD_COUNT);
"#,
    );
    assert_eq!(out, "int(24)\nint(24)\n");
}

/// Verifies `parse()` and `localtime()` report php-src's UTF-8 byte offsets on multibyte
/// input. ICU reports UTF-16 code-unit positions, so `localtime()` used to stop at 12 for a
/// 17-byte Russian date; php-src's `dateformat_parse_utf8_offset.phpt` requires byte offsets.
#[test]
fn test_review_intl_date_parse_offsets_use_utf8_bytes() {
    if skip_without_intl("test_review_intl_date_parse_offsets_use_utf8_bytes") { return; }
    let out = compile_and_run(
        r#"<?php
$fmt = new IntlDateFormatter("ru_RU", IntlDateFormatter::NONE, IntlDateFormatter::NONE, "UTC", null, "d MMMM yyyy");
$text = $fmt->format(1741132800);
$localOffset = 0;
$tm = $fmt->localtime($text, $localOffset);
$parseOffset = 0;
$fmt->parse($text, $parseOffset);
var_dump($localOffset === strlen($text));
var_dump($parseOffset === strlen($text));
var_dump($tm["tm_mday"]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nint(5)\n");
}

/// Verifies the UConverter callback decoder routes a four-byte lead through the four-byte
/// branch instead of accepting it as a truncated two-byte sequence.
#[test]
fn test_review_uconverter_decode_next_keeps_four_byte_leads() {
    if skip_without_intl("test_review_uconverter_decode_next_keeps_four_byte_leads") { return; }
    let out = compile_and_run(
        r#"<?php
$converter = new UConverter("UTF-8", "UTF-8");
var_dump(__elephc_uconverter_decode_next("\u{1F600}", 0));
"#,
    );
    assert_eq!(out, "array(2) {\n  [0]=>\n  int(128512)\n  [1]=>\n  int(4)\n}\n");
}

/// Verifies php-src's uncloneable Intl wrappers reject `clone`.
///
/// `Collator` and `IntlIterator` are explicitly uncloneable in PHP 8.5 even though
/// other handle-owning Intl classes clone normally.
#[test]
fn test_review_uncloneable_intl_objects_match_php() {
    if skip_without_intl("test_review_uncloneable_intl_objects_match_php") { return; }
    let out = compile_and_run(
        r#"<?php
foreach ([new Collator("en_US"), IntlTimeZone::createEnumeration("US")] as $object) {
    try { clone $object; echo "cloneable\n"; }
    catch (Error $e) { echo $e->getMessage(), "\n"; }
}
$calendar = IntlCalendar::createInstance();
$clone = clone $calendar;
var_dump($clone instanceof IntlCalendar);
"#,
    );
    assert_eq!(
        out,
        "Trying to clone an uncloneable object of class Collator\n\
         Trying to clone an uncloneable object of class IntlIterator\n\
         bool(true)\n"
    );
}

/// Verifies dynamic Intl callables reject null for non-nullable object parameters.
///
/// The checker validates a direct call site, but a `$callable(...)` site only knows
/// the callback's type. Intl's synthetic functions cross the bridge without an entry
/// guard, so the lowering-time pre-check must reject the clear null/object mismatch.
#[test]
fn test_review_dynamic_intl_callable_rejects_null_object() {
    if skip_without_intl("test_review_dynamic_intl_callable_rejects_null_object") { return; }
    let out = compile_and_run(
        r#"<?php
$calendar = intlcal_create_instance();
$equals = "intlcal_equals";
try { $equals($calendar, null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$format = "numfmt_format";
try { $format(null, 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$formatter = numfmt_create("en_US", NumberFormatter::DECIMAL);
var_dump($format($formatter, 1.5));
"#,
    );
    assert_eq!(
        out,
        "intlcal_equals(): Argument #2 ($other) must be of type IntlCalendar, null given\n\
         numfmt_format(): Argument #1 ($formatter) must be of type NumberFormatter, null given\n\
         string(3) \"1.5\"\n"
    );
}

/// Verifies dynamic Intl callables use php-src's internal arity wording.
///
/// Intl synthetic functions cross the bridge like internal functions, so a missing
/// argument reports `numfmt_format() expects at least 2 arguments, 1 given`, not the
/// user-function `Too few arguments to function ...` form.
#[test]
fn test_review_dynamic_intl_callable_arity_message() {
    if skip_without_intl("test_review_dynamic_intl_callable_arity_message") { return; }
    let out = compile_and_run(
        r#"<?php
$formatter = numfmt_create("en_US", NumberFormatter::DECIMAL);
$format = "numfmt_format";
try { $format($formatter); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "numfmt_format() expects at least 2 arguments, 1 given\n");
}

/// Verifies a prelude-provided Intl builtin constructor refuses surplus arguments from
/// `new $c(...)` with php's `ArgumentCountError`, and resets the global Intl error first.
#[test]
fn test_review_dynamic_new_surplus_number_formatter_throws() {
    if skip_without_intl("test_review_dynamic_new_surplus_number_formatter_throws") { return; }
    let out = compile_and_run(
        r#"<?php
function f(string $c) {
    try { $o = new $c("en_US", NumberFormatter::DECIMAL, null, "extra"); echo get_class($o), " ok\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
numfmt_create("en_US", -1);
echo intl_get_error_code() === 0 ? "before=zero\n" : "before=error\n";
f("NumberFormatter");
echo "after=", intl_get_error_code(), "\n";
"#,
    );
    assert_eq!(
        out,
        "before=error\nArgumentCountError: NumberFormatter::__construct() expects at most 3 arguments, 4 given\nafter=0\n"
    );
}

/// Verifies `new $c(1)` targeting IntlBreakIterator reaches the guard-only constructor's
/// private-constructor Error and keeps the preceding Intl error state, as PHP 8.5 does.
#[test]
fn test_review_dynamic_new_intl_break_iterator_reports_private_constructor_error() {
    if skip_without_intl("test_review_dynamic_new_intl_break_iterator_reports_private_constructor_error") { return; }
    let out = compile_and_run(
        r#"<?php
function f(string $c) {
    try { $o = new $c(1); echo get_class($o), " ok\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
numfmt_create("en_US", -1);
echo intl_get_error_code() === 0 ? "before=zero\n" : "before=error\n";
f("IntlBreakIterator");
echo intl_get_error_code() === 0 ? "after=zero\n" : "after=error\n";
"#,
    );
    assert_eq!(
        out,
        "before=error\n\
         Error: Call to private IntlBreakIterator::__construct() from global scope\n\
         after=error\n"
    );
}

/// Verifies `MessageFormatter`'s prelude constructor reports PHP's exact arity for surplus
/// arguments from `new $c(...)` instead of reading its adapter defaults as optional parameters.
#[test]
fn test_review_dynamic_new_surplus_message_formatter_reports_exact_arity() {
    if skip_without_intl("test_review_dynamic_new_surplus_message_formatter_reports_exact_arity") { return; }
    let out = compile_and_run(
        r#"<?php
function f(string $c) {
    try { $o = new $c(1, 2, 3); echo get_class($o), " ok\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
f("MessageFormatter");
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: MessageFormatter::__construct() expects exactly 2 arguments, 3 given\n"
    );
}

/// Verifies Collator's hidden `func_num_args()` collector is not read as a visible variadic,
/// so a surplus dynamic-new reports PHP's exact arity.
#[test]
fn test_review_dynamic_new_surplus_collator_reports_exact_arity() {
    if skip_without_intl("test_review_dynamic_new_surplus_collator_reports_exact_arity") { return; }
    let out = compile_and_run(
        r#"<?php
function f(string $c) {
    try { $o = new $c("en_US", "extra"); echo get_class($o), " ok\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
f("Collator");
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: Collator::__construct() expects exactly 1 argument, 2 given\n"
    );
}

/// Verifies an IntlListFormatter arity refusal preserves the preceding Intl error state.
#[test]
fn test_review_dynamic_new_intl_list_formatter_preserves_error_state() {
    if skip_without_intl("test_review_dynamic_new_intl_list_formatter_preserves_error_state") { return; }
    let out = compile_and_run(
        r#"<?php
function f(string $c) {
    try { $o = new $c(); echo get_class($o), " ok\n"; }
    catch (Throwable $e) { echo get_class($e), "\n"; }
}
numfmt_create("en_US", -1);
$before = intl_get_error_code();
echo $before === 0 ? "before=zero\n" : "before=error\n";
f("IntlListFormatter");
$after = intl_get_error_code();
echo $after === $before ? "after=unchanged\n" : "after=changed:$before:$after\n";
"#,
    );
    assert_eq!(out, "before=error\nArgumentCountError\nafter=unchanged\n");
}

/// Verifies a non-finite `NumberFormatter::parse()` result survives the bridge.
///
/// The shim prints doubles with printf's lowercase `nan`, and PHP's `(float)"nan"`
/// is 0. The decoder therefore restores `NAN`/`INF` explicitly instead of treating
/// the textual spelling as an ordinary numeric string.
#[test]
fn test_review_number_formatter_parse_nan_round_trips() {
    if skip_without_intl("test_review_number_formatter_parse_nan_round_trips") { return; }
    let out = compile_and_run(
        r#"<?php
$formatter = new NumberFormatter("en_US", NumberFormatter::DECIMAL);
var_dump($formatter->parse("NaN"));
"#,
    );
    assert_eq!(out, "float(NAN)\n");
}

/// Verifies `formatObject()` keeps the millisecond precision PHP exposes through ICU.
#[test]
fn test_review_intl_format_object_keeps_microseconds() {
    if skip_without_intl("test_review_intl_format_object_keeps_microseconds") { return; }
    let out = compile_and_run(
        r#"<?php
$date = new DateTime("2024-01-02 03:04:05.123456", new DateTimeZone("UTC"));
var_dump(IntlDateFormatter::formatObject($date, "yyyy-MM-dd HH:mm:ss.SSSSSS", "en_US"));
"#,
    );
    assert_eq!(out, "string(26) \"2024-01-02 03:04:05.123000\"\n");
}

/// Replays php-src `gh23094.phpt`: NumberFormatter parse offsets are UTF-8 byte positions.
///
/// ICU's ParsePosition is a UTF-16 code-unit index, so an emoji prefix or an offset inside a
/// multibyte character used to shift the parse start and report the wrong output offset.
#[test]
fn test_review_number_formatter_parse_offsets_use_utf8_bytes() {
    if skip_without_intl("test_review_number_formatter_parse_offsets_use_utf8_bytes") { return; }
    let out = compile_and_run(
        r#"<?php
$prefix = "\u{1F600}";
$formatter = new NumberFormatter("en_US", NumberFormatter::DECIMAL);
$offset = strlen($prefix);
var_dump($formatter->parse($prefix . "123", NumberFormatter::TYPE_INT32, $offset));
var_dump($offset);
$offset = 1;
var_dump($formatter->parse("\u{00E9}123", NumberFormatter::TYPE_INT32, $offset));
var_dump($offset);
var_dump(intl_is_failure($formatter->getErrorCode()));

$formatter = new NumberFormatter("en_US", NumberFormatter::CURRENCY);
$offset = strlen($prefix);
$currency = null;
var_dump($formatter->parseCurrency($prefix . '$123.45', $currency, $offset));
var_dump($currency);
var_dump($offset);
$offset = 1;
$currency = null;
var_dump($formatter->parseCurrency("\u{00E9}" . '$123.45', $currency, $offset));
var_dump($currency);
var_dump($offset);
var_dump(intl_is_failure($formatter->getErrorCode()));
"#,
    );
    assert_eq!(
        out,
        "int(123)\nint(7)\nbool(false)\nint(1)\nbool(true)\nfloat(123.45)\nstring(3) \"USD\"\nint(11)\nbool(false)\nNULL\nint(1)\nbool(true)\n"
    );
}

/// Verifies reflected non-public constructors throw `ReflectionException` instead of running.
#[test]
fn test_review_reflection_class_rejects_non_public_constructors() {
    let out = compile_and_run(
        r#"<?php
class ProtectedCtor { protected function __construct() {} }
class PrivateCtor { private function __construct() {} }
class ProtectedBase { protected function __construct(public int $n = 1) {} }
class ProtectedChild extends ProtectedBase {}
class PrivateBase { private function __construct(public int $n = 2) {} }
class PrivateChild extends PrivateBase {}
foreach (["ProtectedCtor", "PrivateCtor", "ProtectedChild", "PrivateChild"] as $name) {
    try {
        (new ReflectionClass($name))->newInstanceArgs([]);
        echo "$name constructed\n";
    } catch (Throwable $error) {
        echo get_class($error), ": ", $error->getMessage(), "\n";
    }
}
// PHP does not inherit a private constructor: the descendant has none, so the ordinary
// constructor call reports `Call to private Owner::__construct()` rather than reflection's
// non-public-constructor exception.
try {
    echo (new ReflectionClass("PrivateChild"))->newInstance()->n, "\n";
} catch (Throwable $error) {
    echo get_class($error), ": ", $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "ReflectionException: Access to non-public constructor of class ProtectedCtor\n\
         ReflectionException: Access to non-public constructor of class PrivateCtor\n\
         ReflectionException: Access to non-public constructor of class ProtectedChild\n\
         Error: Call to private PrivateBase::__construct() from scope PrivateChild\n\
         Error: Call to private PrivateBase::__construct() from scope PrivateChild\n"
    );
}

/// Verifies the decoder applies the default quote policy for its supported entities.
#[test]
fn test_review_html_entity_decode_default_and_ent_quotes() {
    let out = compile_and_run(
        r#"<?php
var_dump(html_entity_decode("&quot;x&quot;"));
var_dump(html_entity_decode("&quot;x&quot;", ENT_QUOTES));
var_dump(html_entity_decode("&lt;a&gt;&amp;", ENT_QUOTES, "UTF-8"));
var_dump(html_entity_decode("&#65;&#x42;", ENT_QUOTES));
var_dump(html_entity_decode("&#67;", ENT_QUOTES | ENT_SUBSTITUTE));
var_dump(bin2hex(html_entity_decode("&#x200D;", ENT_NOQUOTES, "UTF-8")));
"#,
    );
    assert_eq!(
        out,
        "string(3) \"\"x\"\"\nstring(3) \"\"x\"\"\nstring(4) \"<a>&\"\nstring(2) \"AB\"\nstring(1) \"C\"\nstring(6) \"e2808d\"\n"
    );
}

/// Verifies `IntlDateFormatter::localtime()` reports the formatter zone's DST state.
#[test]
fn test_review_intl_localtime_reports_dst() {
    if skip_without_intl("test_review_intl_localtime_reports_dst") { return; }
    let out = compile_and_run(
        r#"<?php
$formatter = new IntlDateFormatter(
    "en_US",
    IntlDateFormatter::NONE,
    IntlDateFormatter::NONE,
    "America/Los_Angeles",
    IntlDateFormatter::GREGORIAN,
    "yyyy-MM-dd HH:mm:ss"
);
var_dump($formatter->localtime("2025-07-15 12:00:00")["tm_isdst"]);
var_dump($formatter->localtime("2025-01-15 12:00:00")["tm_isdst"]);
"#,
    );
    assert_eq!(out, "int(1)\nint(0)\n");
}

/// Verifies `UConverter` leaves legitimate `0x1A` bytes intact in multi-byte targets.
///
/// The shim used to rewrite every `0x1A` byte with the configured substitution text, which
/// corrupted UTF-16 output such as `1A 01`.
#[test]
fn test_review_uconverter_keeps_utf16_substitution_byte() {
    if skip_without_intl("test_review_uconverter_keeps_utf16_substitution_byte") { return; }
    let out = compile_and_run(
        r#"<?php
$with_bom = new UConverter("UTF-16", "UTF-8");
echo bin2hex($with_bom->convert("\xC4\x9A")), "\n";
$little_endian = new UConverter("UTF-16LE", "UTF-8");
echo bin2hex($little_endian->convert("a\x1Ab")), "\n";
"#,
    );
    assert_eq!(out, "fffe1a01\n61001a006200\n");
}

/// Verifies dropping Intl wrapper objects releases their bridge handles.
#[test]
fn test_review_intl_handles_released_on_unset_and_clone() {
    if skip_without_intl("test_review_intl_handles_released_on_unset_and_clone") { return; }
    let out = compile_and_run(
        r#"<?php
$before = elephc_intl_live_count();
$formatter = new IntlDateFormatter("en_US", IntlDateFormatter::FULL, IntlDateFormatter::FULL);
var_dump(elephc_intl_live_count() - $before);
$clone = clone $formatter;
var_dump(elephc_intl_live_count() - $before);
unset($formatter);
var_dump(elephc_intl_live_count() - $before);
unset($clone);
var_dump(elephc_intl_live_count() - $before);
"#,
    );
    assert_eq!(out, "int(1)\nint(2)\nint(1)\nint(0)\n");
}

/// Verifies a bridge result above the fixed 1 MiB buffer is fetched intact.
#[test]
fn test_review_intl_large_bridge_result_is_not_truncated() {
    if skip_without_intl("test_review_intl_large_bridge_result_is_not_truncated") { return; }
    let out = compile_and_run_with_heap_size(
        r#"<?php
$transliterator = Transliterator::create("Any-Latin");
$input = str_repeat("a", 1100000);
$output = $transliterator->transliterate($input);
var_dump(strlen($output));
var_dump(substr($output, 0, 3));
"#,
        64 * 1024 * 1024,
    );
    assert_eq!(out, "int(1100000)\nstring(3) \"aaa\"\n");
}

/// Verifies `IntlIterator::current()`/`key()` stay in bounds after iteration ends.
#[test]
fn test_review_intl_iterator_reads_stay_in_bounds() {
    if skip_without_intl("test_review_intl_iterator_reads_stay_in_bounds") { return; }
    let out = compile_and_run(
        r#"<?php
$iterator = IntlTimeZone::createEnumeration();
$iterator->rewind();
while ($iterator->valid()) {
    $iterator->next();
}
var_dump($iterator->valid());
var_dump($iterator->current());
var_dump($iterator->key());
"#,
    );
    assert_eq!(out, "bool(false)\nNULL\nNULL\n");
}

/// Verifies `locale_set_default("")` restores the captured system default.
#[test]
fn test_review_intl_locale_set_default_empty_resets_to_system() {
    if skip_without_intl("test_review_intl_locale_set_default_empty_resets_to_system") { return; }
    let out = compile_and_run(
        r#"<?php
$system = locale_get_default();
locale_set_default("fr_FR");
var_dump(locale_get_default());
locale_set_default("");
var_dump(locale_get_default() === $system);
"#,
    );
    assert_eq!(out, "string(5) \"fr_FR\"\nbool(true)\n");
}

/// Verifies a static callable arity guard evaluates arguments before raising PHP's error.
///
/// PHP runs the argument list first, then validates arity; the direct-callable path used to
/// throw before any argument was lowered, dropping side effects. A caught throw clears the
/// compiler's flow-sensitive callable facts at the try join, so each case is its own program.
#[test]
fn test_review_static_callable_arity_guard_keeps_argument_side_effects() {
    let out = compile_and_run(
        r#"<?php
function side(): int { echo "side|"; return 1; }
$callable = "strlen";
try {
    $callable(side(), side());
} catch (ArgumentCountError $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(out, "side|side|strlen() expects exactly 1 argument, 2 given\n");
}

/// Verifies a static callable type guard says what PHP says after evaluating the argument.
#[test]
fn test_review_static_callable_type_guard_uses_php_message() {
    let out = compile_and_run(
        r#"<?php
$object = new stdClass();
$callable = "strlen";
try {
    $callable($object);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "strlen(): Argument #1 ($string) must be of type string, stdClass given\n"
    );
}

/// Verifies `NumberFormatter::parse()` defaults to TYPE_DOUBLE and keeps float attributes.
#[test]
fn test_review_number_formatter_parse_defaults_and_float_attributes() {
    if skip_without_intl("test_review_number_formatter_parse_defaults_and_float_attributes") { return; }
    let out = compile_and_run(
        r#"<?php
$formatter = new NumberFormatter("en_US", NumberFormatter::DECIMAL);
var_dump($formatter->parse("123"));
var_dump($formatter->parse("1.5"));
var_dump($formatter->parse("123", NumberFormatter::TYPE_INT64));
try {
    $formatter->parse("123", 0);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
var_dump($formatter->setAttribute(NumberFormatter::ROUNDING_INCREMENT, 0.5));
var_dump($formatter->getAttribute(NumberFormatter::ROUNDING_INCREMENT));
var_dump($formatter->getAttribute(NumberFormatter::MULTIPLIER));
"#,
    );
    assert_eq!(
        out,
        "float(123)\nfloat(1.5)\nint(123)\n\
         NumberFormatter::parse(): Argument #2 ($type) must be a NumberFormatter::TYPE_* constant\n\
         bool(true)\nfloat(0.5)\nint(1)\n"
    );
}

/// Verifies unpublished normalization forms throw instead of silently becoming NFC.
#[test]
fn test_review_normalizer_rejects_invalid_forms() {
    if skip_without_intl("test_review_normalizer_rejects_invalid_forms") { return; }
    let out = compile_and_run(
        r#"<?php
try {
    Normalizer::normalize("a", 99);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
try {
    normalizer_normalize("a", 99);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
var_dump(Normalizer::getRawDecomposition("a", 99));
var_dump(Normalizer::isNormalized("ABC"));
var_dump(normalizer_is_normalized("ABC"));
var_dump(Normalizer::isNormalized("A\xCC\x8A"));
var_dump(normalizer_is_normalized("A\xCC\x8A"));
"#,
    );
    assert_eq!(
        out,
        "Normalizer::normalize(): Argument #2 ($form) must be a a valid normalization form\n\
         normalizer_normalize(): Argument #2 ($form) must be a a valid normalization form\n\
         string(0) \"\"\n\
         bool(true)\nbool(true)\nbool(false)\nbool(false)\n"
    );
}

/// Verifies `IntlPartsIterator::getRuleStatus()` reports the current part's rule status.
#[test]
fn test_review_parts_iterator_rule_status() {
    if skip_without_intl("test_review_parts_iterator_rule_status") { return; }
    let out = compile_and_run(
        r#"<?php
$parts = IntlBreakIterator::createWordInstance("en")->getPartsIterator();
$parts->getBreakIterator()->setText("Hello world 42");
foreach ($parts as $part) {
    echo "[", $part, "]=", $parts->getRuleStatus(), "\n";
}
"#,
    );
    assert_eq!(out, "[Hello]=200\n[ ]=0\n[world]=200\n[ ]=0\n[42]=100\n");
}

/// Verifies the procedural wall-time setters reject invalid options with PHP's ValueError.
#[test]
fn test_review_procedural_wall_time_option_validation() {
    if skip_without_intl("test_review_procedural_wall_time_option_validation") { return; }
    let out = compile_and_run(
        r#"<?php
$calendar = IntlCalendar::createInstance("UTC");
try {
    intlcal_set_repeated_wall_time_option($calendar, 5);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
try {
    intlcal_set_skipped_wall_time_option($calendar, -1);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "intlcal_set_repeated_wall_time_option(): Argument #2 ($option) must be either \
         IntlCalendar::WALLTIME_FIRST or IntlCalendar::WALLTIME_LAST\n\
         intlcal_set_skipped_wall_time_option(): Argument #2 ($option) must be one of \
         IntlCalendar::WALLTIME_FIRST, IntlCalendar::WALLTIME_LAST, or IntlCalendar::WALLTIME_NEXT_VALID\n"
    );
}

/// Verifies a dynamic Intl callable string still requests the Intl bridge surface.
#[test]
fn test_review_dynamic_intl_callable_links_the_bridge() {
    if skip_without_intl("test_review_dynamic_intl_callable_links_the_bridge") { return; }
    let out = compile_and_run(
        r#"<?php
$callable = "grapheme_strlen";
var_dump($callable("abc"));
"#,
    );
    assert_eq!(out, "int(3)\n");
}

/// Verifies a UConverter subclass without callback overrides still uses ICU, not the
/// PHP-side callback fallback that exists only for real overrides.
#[test]
fn test_review_uconverter_subclass_without_overrides_uses_icu() {
    if skip_without_intl("test_review_uconverter_subclass_without_overrides_uses_icu") { return; }
    let out = compile_and_run(
        r#"<?php
class PlainConverter extends UConverter {}
$plain = new PlainConverter("ascii", "utf-8");
$plain->setSubstChars("X");
echo bin2hex($plain->convert("é")), "|";
$base = new UConverter("ascii", "utf-8");
$base->setSubstChars("X");
echo bin2hex($base->convert("é")), "\n";
"#,
    );
    assert_eq!(out, "58|58\n");
}

/// Verifies `locale_compose([])` returns false instead of demanding a language key.
///
/// php-src only reports the missing `language` ValueError for a non-empty tag set; an empty
/// one composes to false. Both the procedural helper and `Locale::composeLocale()` had the
/// guard applied before the emptiness check.
#[test]
fn test_review_locale_compose_empty_subtags_returns_false() {
    if skip_without_intl("test_review_locale_compose_empty_subtags_returns_false") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(locale_compose([]));
var_dump(Locale::composeLocale([]));
var_dump(locale_compose(["language" => "en", "region" => "US"]));
try {
    locale_compose(["region" => "US"]);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nstring(5) \"en_US\"\n\
         locale_compose(): Argument #1 ($subtags) must contain a \"language\" key\n"
    );
}

/// Verifies `IntlDateFormatter::create()` returns null for recoverable style failures.
///
/// php-src validates the date/time styles (including the 8.5 `RELATIVE_*` range) and the
/// `PATTERN` pair before the locale, calendar, and zone, records the error, and returns null;
/// the constructor throws `IntlException` instead. elephc previously let `create()` build a
/// formatter for an illegal style and made `datefmt_create()` throw the constructor's error.
#[test]
fn test_review_date_formatter_create_reports_recoverable_style_failures() {
    if skip_without_intl("test_review_date_formatter_create_reports_recoverable_style_failures") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(IntlDateFormatter::create("en_US", 4, 0));
echo intl_get_error_message(), "\n";
var_dump(datefmt_create("en_US", 0, 4));
echo intl_get_error_message(), "\n";
$formatter = datefmt_create("en_US", 0, 0);
echo intl_get_error_message(), "\n";
var_dump($formatter instanceof IntlDateFormatter);
var_dump(IntlDateFormatter::create("en_US", -2, 0));
echo intl_get_error_message(), "\n";
var_dump(IntlDateFormatter::create("en_US", 0, 0) instanceof IntlDateFormatter);
echo intl_get_error_message(), "\n";
var_dump(IntlDateFormatter::create("en_US", IntlDateFormatter::RELATIVE_FULL, IntlDateFormatter::NONE) instanceof IntlDateFormatter);
var_dump(datefmt_create("en_US", IntlDateFormatter::RELATIVE_FULL, IntlDateFormatter::NONE) instanceof IntlDateFormatter);
try {
    new IntlDateFormatter("en_US", 4, 0);
} catch (IntlException $error) {
    echo $error->getMessage(), "\n";
}
new IntlDateFormatter("en_US");
echo intl_get_error_message(), "\n";
try {
    new IntlDateFormatter("@@bogus@@", 4, 0);
} catch (IntlException $error) {
    echo $error->getMessage(), "\n";
}
try {
    new IntlDateFormatter("en_US", 0, 0, "Bogus/Zone", 5);
} catch (IntlException $error) {
    echo $error->getMessage(), "\n";
}
ini_set("intl.use_exceptions", "1");
try {
    datefmt_create("en_US", 4, 0);
} catch (IntlException $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "NULL\n\
         IntlDateFormatter::create(): invalid date format style: U_ILLEGAL_ARGUMENT_ERROR\n\
         NULL\n\
         datefmt_create(): invalid time format style: U_ILLEGAL_ARGUMENT_ERROR\n\
         U_ZERO_ERROR\n\
         bool(true)\n\
         NULL\n\
         IntlDateFormatter::create(): datefmt_create: time format must be IntlDateFormatter::PATTERN if date format is IntlDateFormatter::PATTERN: U_ILLEGAL_ARGUMENT_ERROR\n\
         bool(true)\n\
         U_ZERO_ERROR\n\
         bool(true)\n\
         bool(true)\n\
         IntlDateFormatter::__construct(): invalid date format style\n\
         U_ZERO_ERROR\n\
         IntlDateFormatter::__construct(): invalid date format style\n\
         IntlDateFormatter::__construct(): Invalid value for calendar type; it must be one of IntlDateFormatter::TRADITIONAL (locale's default calendar) or IntlDateFormatter::GREGORIAN. Alternatively, it can be an IntlCalendar object\n\
         datefmt_create(): invalid date format style\n"
    );
}

/// Verifies the calendar factories replace, rather than leak, the constructor's handle.
///
/// `IntlCalendar::__elephc_open()`/`__elephc_from_handle()` build the object with `new static`,
/// which for `IntlGregorianCalendar` opens an ICU calendar in its constructor. The factory then
/// overwrote that handle without closing it, leaking one live handle per creation.
#[test]
fn test_review_intl_calendar_factories_do_not_leak_constructor_handles() {
    if skip_without_intl("test_review_intl_calendar_factories_do_not_leak_constructor_handles") { return; }
    let out = compile_and_run(
        r#"<?php
$before = elephc_intl_live_count();
$calendar = IntlCalendar::createInstance("UTC", "en_US");
$after_create = elephc_intl_live_count() - $before;
unset($calendar);
$after_unset = elephc_intl_live_count() - $before;
$gregorian = IntlGregorianCalendar::createFromDate(2020, 5, 10);
$after_factory = elephc_intl_live_count() - $before;
unset($gregorian);
echo "$after_create $after_unset $after_factory ", elephc_intl_live_count() - $before, "\n";
"#,
    );
    assert_eq!(out, "1 0 1 0\n");
}

/// Verifies break-iterator factories allocate their wrapper without calling the throwing
/// public base constructor, while `new IntlBreakIterator()` still reaches PHP's Error.
#[test]
fn test_review_intl_break_iterator_factories_bypass_public_constructor() {
    if skip_without_intl("test_review_intl_break_iterator_factories_bypass_public_constructor") { return; }
    let out = compile_and_run(
        r#"<?php
$word = IntlBreakIterator::createWordInstance("en_US");
$word->setText("Hello world");
var_dump(get_class($word), $word->first(), $word->next());
$character = IntlBreakIterator::createCharacterInstance("en_US");
$character->setText("abc");
var_dump(get_class($character), $character->next());
var_dump(get_class(IntlBreakIterator::createCodePointInstance()));
try {
    new IntlBreakIterator();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "string(26) \"IntlRuleBasedBreakIterator\"\n\
         int(0)\n\
         int(5)\n\
         string(26) \"IntlRuleBasedBreakIterator\"\n\
         int(1)\n\
         string(26) \"IntlCodePointBreakIterator\"\n\
         Call to private IntlBreakIterator::__construct() from global scope\n"
    );
}

/// Verifies a passed null date/time argument to `IntlCalendar::set()` becomes int 0.
///
/// PHP does not trim trailing nulls in `set()`; each supplied null is coerced to 0 with the
/// standard deprecation. The old code treated null as "argument omitted", which changed day 0
/// (the previous month's last day) into day 1.
#[test]
fn test_review_intl_calendar_set_coerces_passed_nulls_to_zero() {
    if skip_without_intl("test_review_intl_calendar_set_coerces_passed_nulls_to_zero") { return; }
    let out = compile_and_run(
        r#"<?php
error_reporting(0);
$calendar = IntlCalendar::createInstance("UTC", "en_US");
$calendar->clear();
var_dump($calendar->set(2020, 5, null));
var_dump($calendar->get(IntlCalendar::FIELD_MONTH), $calendar->get(IntlCalendar::FIELD_DATE));
$calendar->clear();
var_dump($calendar->set(2020, 5, null, null, null, null));
var_dump($calendar->get(IntlCalendar::FIELD_MONTH), $calendar->get(IntlCalendar::FIELD_DATE));
try {
    $calendar->set(2020, 5, 10, 12);
} catch (ArgumentCountError $error) {
    echo $error->getMessage(), "\n";
}
try {
    $calendar->set(2020, 5, 10, 12, 30, 45, 1);
} catch (ArgumentCountError $error) {
    echo $error->getMessage(), "\n";
}
$calendar->clear();
var_dump($calendar->set(2020, 5, 10, 12, 30));
var_dump($calendar->get(IntlCalendar::FIELD_HOUR_OF_DAY), $calendar->get(IntlCalendar::FIELD_MINUTE));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nint(4)\nint(31)\n\
         bool(true)\nint(4)\nint(31)\n\
         IntlCalendar::set() has no variant with exactly 4 parameters\n\
         IntlCalendar::set() expects at most 6 arguments, 7 given\n\
         bool(true)\nint(12)\nint(30)\n"
    );
}

/// Verifies an explicit `null` `toUCallback()` result drops the unit instead of synthesizing a
/// U+FFFD callback entry that PHP never makes.
#[test]
fn test_review_uconverter_explicit_null_to_u_callback_drops_the_unit() {
    if skip_without_intl("test_review_uconverter_explicit_null_to_u_callback_drops_the_unit") { return; }
    let out = compile_and_run(
        r#"<?php
class NullCallbackConverter extends UConverter {
    public function toUCallback($reason, $source, $codeUnits, &$error): string|int|array|null {
        $error = U_ZERO_ERROR;
        return null;
    }
    public function fromUCallback($reason, $source, $codePoint, &$error): string|int|array|null {
        $error = U_ZERO_ERROR;
        if ($reason === UConverter::REASON_UNASSIGNED) {
            echo "unassigned ", dechex($codePoint), "\n";
        }
        return "?";
    }
}
$converter = new NullCallbackConverter("ascii", "utf-8");
var_dump($converter->convert("\x80\xC3\xB1"));
"#,
    );
    assert_eq!(out, "unassigned f1\nunassigned f1\nstring(1) \"?\"\n");
}

/// Verifies a namespaced subclass of a global `UConverter` base keeps its callback override.
///
/// The override scan stripped a leading backslash before deciding whether `extends \Base` was
/// root-anchored, so inside a namespace it recorded `Ns\Base`, missed the real class, and fell
/// back to the plain ICU conversion path.
#[test]
fn test_review_uconverter_namespaced_subclass_of_global_base_keeps_callbacks() {
    if skip_without_intl("test_review_uconverter_namespaced_subclass_of_global_base_keeps_callbacks") { return; }
    let out = compile_and_run(
        r#"<?php
namespace {
class ReviewBaseConverter extends \UConverter {
    public function toUCallback($reason, $source, $codeUnits, &$error): string|int|array|null {
        $error = U_ZERO_ERROR;
        return "X";
    }
}
}
namespace ReviewNs {
class ChildConverter extends \ReviewBaseConverter {
    public function toUCallback($reason, $source, $codeUnits, &$error): string|int|array|null {
        $error = U_ZERO_ERROR;
        return "Z";
    }
}
$converter = new ChildConverter("ascii", "utf-8");
echo $converter->convert("\x80"), "\n";
}
"#,
    );
    assert_eq!(out, "Z\n");
}

/// Verifies `IntlGregorianCalendar::__construct()` keeps PHP's 4-argument rejection.
///
/// The review suspected the trimmed-arity set was missing 4; PHP rejects it too, before any
/// type validation, and only the raw seven-argument call reports "Too many arguments".
#[test]
fn test_review_intl_gregorian_calendar_constructor_arity() {
    if skip_without_intl("test_review_intl_gregorian_calendar_constructor_arity") { return; }
    let out = compile_and_run(
        r#"<?php
error_reporting(0);
try {
    new IntlGregorianCalendar(2020, 5, 10, 12);
} catch (ArgumentCountError $error) {
    echo $error->getMessage(), "\n";
}
try {
    new IntlGregorianCalendar(2020, 5, 10, 12, 30, 45, 1);
} catch (ArgumentCountError $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(out, "No variant with 4 arguments (excluding trailing NULLs)\nToo many arguments\n");
}

/// Dynamic construction of IntlGregorianCalendar keeps both its deprecation and too-many error.
#[test]
fn test_review_dynamic_new_intl_gregorian_calendar_keeps_bespoke_surplus_sequence() {
    if skip_without_intl("test_review_dynamic_new_intl_gregorian_calendar_keeps_bespoke_surplus_sequence") { return; }
    let out = compile_and_run(
        r#"<?php
error_reporting(E_ALL);
$seen = [];
set_error_handler(function (int $errno, string $message) use (&$seen) {
    $seen[] = $errno;
    return true;
});
function make_calendar(string $c) { return new $c(2020, 5, 10, 12, 30, 45, 1); }
try {
    make_calendar("IntlGregorianCalendar");
} catch (Throwable $error) {
    echo get_class($error), ": ", $error->getMessage(), "\n";
}
restore_error_handler();
echo count($seen), ":", ($seen[0] === E_USER_DEPRECATED ? "deprecated" : "unexpected"), "\n";
"#,
    );
    assert_eq!(out, "ArgumentCountError: Too many arguments\n1:deprecated\n");
}

/// DateTimeZone accepts PHP's full ±99:59 range and resolves IANA IDs case-insensitively.
#[test]
fn test_review_datetime_zone_offset_range_and_iana_case() {
    let out = compile_and_run(
        r#"<?php
var_dump((new DateTimeZone("+25:00"))->getName());
var_dump((new DateTimeZone("+99:59"))->getName());
var_dump((new DateTimeZone("asia/kolkata"))->getName());
"#,
    );
    assert_eq!(out, "string(6) \"+25:00\"\nstring(6) \"+99:59\"\nstring(12) \"asia/kolkata\"\n");
}

/// A multibyte trailing token must not panic the compile-time zone splitter.
#[test]
fn test_review_strtotime_multibyte_token_returns_false() {
    let out = compile_and_run(
        r#"<?php
var_dump(strtotime("üü"));
"#,
    );
    assert_eq!(out, "bool(false)\n");
}

/// Collator's `$locale` parameter is required in PHP 8.5.
#[test]
fn test_review_collator_constructor_requires_locale() {
    if skip_without_intl("test_review_collator_constructor_requires_locale") { return; }
    let err = compile_and_run_expect_failure(
        r#"<?php
$class = "Collator";
new $class();
"#,
    );
    assert!(
        err.contains("expects exactly 1 argument")
            || err.contains("expects at least 1 argument")
            || err.contains("at least 1 expected"),
        "{err}"
    );
}

/// `IntlCalendar::set()` with three date arguments keeps the existing time fields.
#[test]
fn test_review_intl_calendar_set_three_args_keeps_time() {
    if skip_without_intl("test_review_intl_calendar_set_three_args_keeps_time") { return; }
    let out = compile_and_run(
        r#"<?php
$c = IntlCalendar::createInstance("UTC");
$c->set(2020, 5, 10, 12, 30, 45);
$c->set(2021, 6, 15);
var_dump($c->get(IntlCalendar::FIELD_HOUR_OF_DAY), $c->get(IntlCalendar::FIELD_MINUTE), $c->get(IntlCalendar::FIELD_SECOND));
$c->set(2020, 5, 10, 12, 30, 45);
intlcal_set($c, 2021, 6, 15);
var_dump($c->get(IntlCalendar::FIELD_HOUR_OF_DAY), $c->get(IntlCalendar::FIELD_MINUTE), $c->get(IntlCalendar::FIELD_SECOND));
"#,
    );
    assert_eq!(out, "int(12)\nint(30)\nint(45)\nint(12)\nint(30)\nint(45)\n");
}

/// A recoverable invalid-pattern failure returns null from the factory when exceptions are off.
#[test]
fn test_review_date_formatter_create_returns_null_on_invalid_pattern() {
    if skip_without_intl("test_review_date_formatter_create_returns_null_on_invalid_pattern") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(IntlDateFormatter::create("en_US", IntlDateFormatter::NONE, IntlDateFormatter::NONE, "UTC", null, "\xFF"));
var_dump(intl_get_error_code() !== 0);
"#,
    );
    assert_eq!(out, "NULL\nbool(true)\n");
}

/// Invalid UTF-8 timezone IDs return null from the procedural factories.
#[test]
fn test_review_timezone_factories_return_null_on_failure() {
    if skip_without_intl("test_review_timezone_factories_return_null_on_failure") { return; }
    let out = compile_and_run(
        r#"<?php
var_dump(intltz_create_time_zone("\xFF"));
var_dump(intltz_from_date_time_zone(new DateTimeZone("WEST")));
"#,
    );
    assert_eq!(out, "NULL\nNULL\n");
}

/// A cyclic array passed to MessageFormatter is packed as PHP's "Array", not a stack overflow.
#[test]
fn test_review_message_formatter_cyclic_array_does_not_recurse() {
    if skip_without_intl("test_review_message_formatter_cyclic_array_does_not_recurse") { return; }
    let out = compile_and_run(
        r#"<?php
$a = [];
$a["self"] =& $a;
$fmt = new MessageFormatter("en_US", "{0}");
var_dump(str_contains($fmt->format([$a]), "Array"));
"#,
    );
    assert!(out.contains("bool(true)"), "{out}");
}

/// Verifies UConverter callback text encodes a toU codepoint and concatenates every array element.
#[test]
fn test_review_uconverter_callback_text_codepoints_and_arrays() {
    if skip_without_intl("test_review_uconverter_callback_text_codepoints_and_arrays") { return; }
    let out = compile_and_run(
        r#"<?php
$converter = new UConverter("UTF-8", "UTF-8");
var_dump(bin2hex(__elephc_uconverter_callback_text(0x1F600, true)));
var_dump(__elephc_uconverter_callback_text(["A", "B"], true));
"#,
    );
    assert_eq!(out, "string(8) \"f09f9880\"\nstring(2) \"AB\"\n");
}

/// A Stringable object is accepted for a string parameter on the dynamic Intl callable path.
#[test]
fn test_review_intl_callable_accepts_stringable() {
    if skip_without_intl("test_review_intl_callable_accepts_stringable") { return; }
    let out = compile_and_run(
        r#"<?php
class S { public function __toString(): string { return "en_US"; } }
$f = "collator_create";
$c = $f(new S);
var_dump($c instanceof Collator);
"#,
    );
    assert_eq!(out, "bool(true)\n");
}

/// PHP code outside the class hierarchy cannot write or read an Intl wrapper's ICU handle.
///
/// The handle indexes a process-global bridge registry, so a public slot let any caller (or a
/// forged `unserialize()` payload) bind an object to another formatter. The slot is `protected`
/// now; the diagnostic comes from the checker, so no ICU archive is needed to observe it.
#[test]
fn test_intl_handle_slot_is_not_reachable_from_php_code() {
    for source in [
        "<?php $f = new NumberFormatter('en_US', NumberFormatter::DECIMAL); $f->__elephc_handle = 1;",
        "<?php $c = new Collator('en_US'); echo $c->__elephc_handle;",
        "<?php $z = IntlTimeZone::createDefault(); $z->__elephc_handle = 7;",
    ] {
        // The checker refuses the program, and this harness reports a checker error as a panic.
        let panic = std::panic::catch_unwind(|| compile_source_expect_backend_error(source))
            .expect_err("the program must not compile");
        let message = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_default();
        assert!(
            message.contains("Cannot access protected property: ") && message.contains("::__elephc_handle"),
            "{source}: {message}"
        );
    }
}

/// The handle accessors and sibling-class reads the prelude relies on still type-check and lower
/// to assembly once the slot is protected (a compile-only check: no ICU archive is linked).
#[test]
fn test_intl_prelude_still_compiles_with_a_protected_handle() {
    let dir = std::env::temp_dir().join(format!("elephc_intl_protected_handle_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = r#"<?php
$cal = IntlCalendar::createInstance('UTC', 'en_US');
$fmt = new IntlDateFormatter('en_US', IntlDateFormatter::SHORT, IntlDateFormatter::SHORT, 'UTC', $cal);
$tz = IntlTimeZone::createTimeZone('UTC');
$conv = new UConverter('UTF-8', 'UTF-8');
$num = new NumberFormatter('en_US', NumberFormatter::DECIMAL);
$col = new Collator('en_US');
$it = IntlBreakIterator::createWordInstance('en_US');
$f2 = clone $num;
echo $fmt->format(0), $num->format(1.5), $col->compare('a', 'b'), intltz_get_id($tz), $it->first();
"#;
    let (user_asm, _runtime_asm, _requirements) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(user_asm.contains("__elephc_handle_value"), "the accessor must be emitted");
}

/// Verifies a bundle behind a `mixed` parameter keeps its own silent read on `??`, while a
/// user `ArrayAccess` object there is still asked `offsetExists` first.
#[test]
fn test_review_resource_bundle_mixed_coalesce_keeps_silent_read() {
    if skip_without_intl("test_review_resource_bundle_mixed_coalesce_keeps_silent_read") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
class Box implements ArrayAccess {
    public function offsetExists(mixed $o): bool { echo "exists "; return false; }
    public function offsetGet(mixed $o): mixed { throw new Exception("get"); }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function read(mixed $o): mixed { return $o["missing"] ?? "default"; }
echo read(new ResourceBundle("en_US", null)), "|", read(new Box()), "|", read(["missing" => 1]), "\n";
"#,
    );
    assert_eq!(out, "default|exists default|1\n");
}

/// ICU reads the constructor's pattern only for the two pattern styles; every other style
/// ignores it, as php-src's `unum_open()` call does.
#[test]
fn test_number_formatter_ignores_the_pattern_of_other_styles() {
    if skip_without_intl("test_number_formatter_ignores_the_pattern_of_other_styles") { return; }
    let out = compile_and_run(
        r#"<?php
$a = new NumberFormatter("en_US", NumberFormatter::DECIMAL, "000.00");
echo $a->format(12.5), "|";
$b = new NumberFormatter("en_US", NumberFormatter::CURRENCY, "000.00");
echo $b->format(12.5), "|";
$c = numfmt_create("en_US", NumberFormatter::DECIMAL, "000.00");
echo numfmt_format($c, 12.5), "|";
$d = new NumberFormatter("en_US", NumberFormatter::PATTERN_DECIMAL, "000.00");
echo $d->format(12.5), "\n";
"#,
    );
    assert_eq!(out, "12.5|$12.50|12.5|012.50\n");
}

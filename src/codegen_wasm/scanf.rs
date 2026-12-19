//! Purpose:
//! `fscanf()` on `wasm32-wasi`: reading one line off a stream and splitting it into fields.
//!
//! Called from:
//! - `runtime` registers the two helpers alongside the file-I/O runtime.
//! - `builtins` parses the format at COMPILE time and emits one token step per conversion.
//! - `capability` refuses a format this pair cannot answer.
//!
//! Key details:
//! - The format is not interpreted at runtime. It must be a literal — as `sprintf`'s must — so
//!   the conversions are known when the module is built and the emitted code is a straight run
//!   of token-and-render steps with no format cursor at all.
//! - **The front end types `fscanf` per target.** On this target the checker answers
//!   `array<mixed>` (`src/builtins/io/fscanf.rs` reads `checker.target.is_wasm()`), which can
//!   hold the TYPED fields php returns: `%d` gives an int, `%f`/`%e`/`%g` a float, `%s` a
//!   string, and a field the line does not supply is a real null cell. The native backend
//!   keeps its `array<string>` declaration and its raw-substring answers; nothing here changes
//!   what it does.
//! - Each conversion has its OWN scanner, because php ends each field where its own syntax
//!   ends, not at whitespace: `%d` takes an optional sign and a run of digits (saturating to
//!   INT_MAX/INT_MIN, measured php-src 8.5.10) and stops at the first non-digit, so `%d%s`
//!   over `12abc` is 12 and `abc`; `%f` takes the decimal grammar below and hands the exact
//!   prefix to `__rt_str_to_f64`, the same correctly-rounded strtod the (float) cast uses.
//!   That is also why two conversions with no whitespace between them are served.
//! - A conversion that matches NOTHING stops the line: php answers null for it and for every
//!   field after it without trying them (`fscanf("abc 12", "%d%d")` is `[null, null]`,
//!   measured). The lowering court-circuits once a scanner reports no match.
//! - `%f`'s grammar, measured on php-src 8.5.10: leading whitespace and one optional sign,
//!   then digits, an optional `.` with digits, and an exponent `e`/`E` with an optional sign
//!   and at least one digit — the exponent is consumed ONLY when complete (`1e` scans as 1.0
//!   and leaves the cursor on the `e`; `1e5x` scans as 100000.0 and leaves it on the `x`).
//!   At least one digit is required somewhere (` `.` alone, `+` alone, `INF`, `NAN` all
//!   answer null — php does not scan the inf/nan words here, unlike the (float) cast).
//! - Two shapes the return type cannot express are given the nearest thing it can. End of
//!   input, where php answers `false`, answers an EMPTY array — falsy in the
//!   `while (($row = fscanf(...)))` loop php's own manual writes. A line with no
//!   non-whitespace byte at all, where php answers `null`, answers the same EMPTY array, for
//!   the same reason; a program that counts the result of a blank line would hit php's own
//!   `count(null)` TypeError, so there is no count to preserve.

use super::wat::WatModule;

/// Offset of this module's syscall scratch: 32 bytes.
///
/// +0/+4 the one-byte read's iovec, +8 the byte count `fd_read` reports, +12 the staged byte,
/// +16..24 the f64 bits `__rt_scan_float` parses a field into ( `__rt_str_to_f64` writes its
/// answer through an out pointer). Carved from the hole between `parse_url`'s parts table and
/// the directory state; the strtod bignum region lives at the float scratch BASE (+0..+8192),
/// far below this offset, so a parse cannot clobber the iovec.
pub(super) const SCAN_SCRATCH: u32 = 0x5100;

/// Where `__rt_scan_float` parks the parsed f64 bits: SCAN_SCRATCH + 16.
pub(super) const SCAN_FLOAT_BITS: u32 = SCAN_SCRATCH + 16;

/// Bytes reserved above.
pub(super) const SCAN_SCRATCH_BYTES: u32 = 32;

/// First size tried for a line read off a real fd, doubled until the line fits.
const LINE_START: u32 = 128;

/// Capacity past which a line read off a real fd cannot grow any further, which is where
/// doubling an i32 byte count would stop being representable. A line that reaches it stops on
/// the allocator's named out-of-memory fatal rather than being cut short.
const LINE_MAX: u32 = 1 << 30;

/// The bit marking a stream handle as an in-memory stream. Mirrors `files::MEMSTREAM_FLAG`.
const MEMSTREAM_FLAG: u32 = 0x4000_0000;

/// Proves the scratch fits the hole it is carved from.
///
/// It sits BETWEEN two tables rather than at the top of the region, so the usual
/// "does it fit the region" assertion is not enough — running past 32 bytes would land in the
/// directory state, which is live. Both bounds are checked.
const _: () = assert!(
    SCAN_SCRATCH + SCAN_SCRATCH_BYTES <= 0x5200
        && SCAN_SCRATCH + SCAN_SCRATCH_BYTES <= super::runtime::FLOAT_SCRATCH_SIZE,
    "the scanf scratch overruns the hole before the directory state"
);

/// Adds the line reader and the token scanners to `wm`.
///
/// Requires the heap runtime, the WASI `fd_read` import, `files`'s memstream layout, and —
/// for `__rt_scan_float` — the float runtime's `__rt_str_to_f64` and `$__float_scratch`
/// global, all of which a command module always carries.
pub(super) fn emit_scanf_runtime(wm: &mut WatModule) {
    wm.add_raw_func(&rt_stream_read_line());
    wm.add_raw_func(RT_SCAN_TOKEN);
    wm.add_raw_func(RT_SCAN_INT);
    wm.add_raw_func(&rt_scan_float());
}

/// `__rt_stream_read_line`: one line off a stream, as an OWNED heap block the caller frees.
///
/// The trailing newline is not part of the answer and is consumed, so the next call starts on
/// the next line. `ok = 0` means there was nothing left at all, which is distinct from an empty
/// line — that answers `ok = 1` with a zero length, because php's `fscanf` treats a blank line
/// as a line.
///
/// An in-memory stream is scanned in place and its position advanced; a real fd is read ONE
/// BYTE AT A TIME. That is deliberate rather than lazy: reading a block and seeking back is
/// faster but wrong on a stream that cannot seek, and `fscanf` has to leave the position
/// exactly after the newline for the next call. Lines are short and this runs once per line.
fn rt_stream_read_line() -> String {
    format!(
        r#"(func $__rt_stream_read_line (param $h i32) (result i32 i32 i32)
  (local $d i32) (local $pos i64) (local $len i64) (local $base i32)
  (local $i i32) (local $end i32) (local $line i32) (local $n i32)
  (local $cap i32) (local $buf i32) (local $grown i32) (local $byte i32) (local $got i32)
  (if (i32.lt_s (local.get $h) (i32.const 0))
    (then (return (i32.const 0) (i32.const 0) (i32.const 0))))     ;; not a stream
  (if (i32.and (local.get $h) (i32.const {flag})) (then
    ;; -- in-memory: the bytes are already here, so scan them and move the position --
    (local.set $d (i32.and (local.get $h) (i32.const {unflag})))
    (local.set $pos (i64.load (i32.add (local.get $d) (i32.const 16))))
    (local.set $len (i64.load (local.get $d)))
    (if (i64.ge_u (local.get $pos) (local.get $len))
      (then (return (i32.const 0) (i32.const 0) (i32.const 0))))   ;; nothing left
    (local.set $base (i32.load (i32.add (local.get $d) (i32.const 32))))
    (local.set $i (i32.wrap_i64 (local.get $pos)))
    (local.set $end (i32.wrap_i64 (local.get $len)))
    (block $found (loop $scan
      (br_if $found (i32.ge_u (local.get $i) (local.get $end)))
      (br_if $found (i32.eq (i32.load8_u (i32.add (local.get $base) (local.get $i)))
                            (i32.const 10)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $scan)))
    (local.set $n (i32.sub (local.get $i) (i32.wrap_i64 (local.get $pos))))
    ;; step past the newline when there was one; otherwise stop at the end
    (i64.store (i32.add (local.get $d) (i32.const 16))
      (i64.extend_i32_u (select (i32.add (local.get $i) (i32.const 1))
                                (local.get $i)
                                (i32.lt_u (local.get $i) (local.get $end)))))
    (local.set $line (call $__rt_heap_alloc
      (select (local.get $n) (i32.const 1) (local.get $n))))       ;; never a zero-byte request
    (if (i32.eqz (local.get $line))
      (then (return (i32.const 0) (i32.const 0) (i32.const 0))))
    (if (local.get $n) (then
      (memory.copy (local.get $line)
                   (i32.add (local.get $base) (i32.wrap_i64 (local.get $pos)))
                   (local.get $n))))
    (return (local.get $line) (local.get $n) (i32.const 1))))
  ;; -- a real fd: one byte at a time, so the position lands exactly after the newline --
  (local.set $cap (i32.const {start}))
  (local.set $buf (call $__rt_heap_alloc (local.get $cap)))
  (if (i32.eqz (local.get $buf))
    (then (return (i32.const 0) (i32.const 0) (i32.const 0))))
  (block $done (loop $read
    (i32.store (i32.add (global.get $__float_scratch) (i32.const {iov}))
               (i32.add (global.get $__float_scratch) (i32.const {stage})))
    (i32.store (i32.add (global.get $__float_scratch) (i32.const {iovlen})) (i32.const 1))
    (br_if $done (i32.ne (call $wasi_fd_read
        (local.get $h)
        (i32.add (global.get $__float_scratch) (i32.const {iov}))
        (i32.const 1)
        (i32.add (global.get $__float_scratch) (i32.const {nread})))
      (i32.const 0)))
    (br_if $done (i32.eqz (i32.load (i32.add (global.get $__float_scratch) (i32.const {nread})))))
    (local.set $got (i32.const 1))                                 ;; a blank line is still a line
    (local.set $byte (i32.load8_u (i32.add (global.get $__float_scratch) (i32.const {stage}))))
    (br_if $done (i32.eq (local.get $byte) (i32.const 10)))        ;; the newline ends it
    (if (i32.eq (local.get $n) (local.get $cap)) (then
      ;; Growth is by checked doubling, never a truncated answer: past the ceiling the line
      ;; cannot be assembled, and a half line published as success would also have eaten the
      ;; byte that was just read.
      (if (i32.ge_u (local.get $cap) (i32.const {max}))
        (then (call $__rt_oom) unreachable))                       ;; elephc-trap:deterministic-oom:scanf-line-ceiling
      (local.set $grown (call $__rt_heap_alloc (i32.shl (local.get $cap) (i32.const 1))))
      (br_if $done (i32.eqz (local.get $grown)))
      (memory.copy (local.get $grown) (local.get $buf) (local.get $n))
      (call $__rt_heap_free (local.get $buf))
      (local.set $buf (local.get $grown))
      (local.set $cap (i32.shl (local.get $cap) (i32.const 1)))))
    (i32.store8 (i32.add (local.get $buf) (local.get $n)) (local.get $byte))
    (local.set $n (i32.add (local.get $n) (i32.const 1)))
    (br $read)))
  (if (i32.eqz (local.get $got)) (then
    (call $__rt_heap_free (local.get $buf))
    (return (i32.const 0) (i32.const 0) (i32.const 0))))            ;; end of input
  (local.get $buf) (local.get $n) (i32.const 1))
"#,
        flag = MEMSTREAM_FLAG,
        unflag = !MEMSTREAM_FLAG,
        start = LINE_START,
        max = LINE_MAX,
        iov = SCAN_SCRATCH,
        iovlen = SCAN_SCRATCH + 4,
        nread = SCAN_SCRATCH + 8,
        stage = SCAN_SCRATCH + 12
    )
}

/// `__rt_scan_token`: the next whitespace-delimited run, and where it ended.
///
/// Leading whitespace is skipped, which is what makes `"   spaced 7 1.5"` scan the same as
/// `"spaced 7 1.5"` — php's rule, and the one the native backend misses. A `tok_len` of zero
/// means the line had nothing left, which the caller renders as php's missing field.
///
/// The token is a SLICE of the line, not a copy: the caller either persists it or hands it to a
/// parser before freeing the line.
const RT_SCAN_TOKEN: &str = r#"(func $__rt_scan_token (param $ptr i32) (param $len i32) (param $pos i32) (result i32 i32 i32)
  (local $i i32) (local $start i32) (local $c i32)
  (local.set $i (local.get $pos))
  (block $lead (loop $skip
    (br_if $lead (i32.ge_u (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (br_if $lead (i32.eqz (i32.or
      (i32.eq (local.get $c) (i32.const 32))                       ;; space
      (i32.and (i32.ge_u (local.get $c) (i32.const 9))
               (i32.le_u (local.get $c) (i32.const 13))))))        ;; \t \n \v \f \r
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br $skip)))
  (local.set $start (local.get $i))
  (block $end (loop $take
    (br_if $end (i32.ge_u (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (br_if $end (i32.or
      (i32.eq (local.get $c) (i32.const 32))
      (i32.and (i32.ge_u (local.get $c) (i32.const 9))
               (i32.le_u (local.get $c) (i32.const 13)))))
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br $take)))
  (i32.add (local.get $ptr) (local.get $start))
  (i32.sub (local.get $i) (local.get $start))
  (local.get $i))
"#;

/// `__rt_scan_int`: php's `%d` field, scanned from `$pos`. Answers
/// `(value i64, new_pos i32, matched i32)`.
///
/// Leading whitespace is skipped, one optional sign is taken, then a run of digits — and
/// NOTHING else: php ends `%d` at the first non-digit, so `12abc` scans as 12 and leaves the
/// cursor on the `a`, `1e3` scans as 1 (NOT 1000 — the (int) cast's float-form continuation
/// is not part of this grammar), and `0x1A` scans as 0. The magnitude accumulates with the
/// same saturating clamp `__rt_str_to_int` uses, which is php-src's own answer measured on
/// 8.5.10: past the cap the value saturates to INT_MAX/INT_MIN while the cursor still walks
/// every digit (`99999999999999999999x` scans as INT_MAX and leaves the cursor on the `x`).
///
/// `matched` is 0 when no digit was seen (`abc`, `-`, `+-5`): php answers null for the field
/// and stops the line there, so `new_pos` is then meaningless and answers `$pos` unchanged.
const RT_SCAN_INT: &str = r#"(func $__rt_scan_int (param $ptr i32) (param $len i32) (param $pos i32) (result i64 i32 i32)
  (local $i i32) (local $c i32) (local $sign i32) (local $val i64) (local $sat i32)
  (local $ndig i32) (local $cap i64) (local $d i64)
  (local.set $i (local.get $pos))
  (block $wse (loop $wsl
    (br_if $wse (i32.ge_s (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.or (i32.and (i32.ge_s (local.get $c) (i32.const 9)) (i32.le_s (local.get $c) (i32.const 13)))
             (i32.eq (local.get $c) (i32.const 32)))
      (then (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $wsl))
      (else (br $wse)))))
  (if (i32.lt_s (local.get $i) (local.get $len)) (then
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.eq (local.get $c) (i32.const 45))
      (then (local.set $sign (i32.const 1)) (local.set $i (i32.add (local.get $i) (i32.const 1))))
      (else (if (i32.eq (local.get $c) (i32.const 43))
        (then (local.set $i (i32.add (local.get $i) (i32.const 1)))))))))
  ;; saturation cap on the MAGNITUDE: 2^63 negative (stored as INT_MIN, compared unsigned),
  ;; 2^63-1 positive — the same pair __rt_str_to_int clamps to
  (if (i32.eq (local.get $sign) (i32.const 1))
    (then (local.set $cap (i64.const -9223372036854775808)))
    (else (local.set $cap (i64.const 9223372036854775807))))
  (block $ide (loop $idl
    (br_if $ide (i32.ge_s (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (br_if $ide (i32.or (i32.lt_s (local.get $c) (i32.const 48)) (i32.gt_s (local.get $c) (i32.const 57))))
    (local.set $ndig (i32.add (local.get $ndig) (i32.const 1)))
    (if (i32.eqz (local.get $sat)) (then
      (local.set $d (i64.extend_i32_u (i32.sub (local.get $c) (i32.const 48))))
      (if (i64.gt_u (local.get $val) (i64.div_u (i64.sub (local.get $cap) (local.get $d)) (i64.const 10)))
        (then (local.set $sat (i32.const 1)) (local.set $val (local.get $cap)))
        (else (local.set $val (i64.add (i64.mul (local.get $val) (i64.const 10)) (local.get $d)))))))
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br $idl)))
  (if (i32.eqz (local.get $ndig))
    (then (return (i64.const 0) (local.get $pos) (i32.const 0))))
  (if (i32.eq (local.get $sign) (i32.const 1))
    (then (local.set $val (i64.sub (i64.const 0) (local.get $val)))))
  (local.get $val) (local.get $i) (i32.const 1))
"#;

/// `__rt_scan_float`: php's `%f`/`%e`/`%g` field, scanned from `$pos`. Answers
/// `(bits i64, new_pos i32, matched i32)` — the bits are the exact f64 `__rt_str_to_f64`
/// rounds the scanned prefix to, the same strtod the (float) cast uses.
///
/// The grammar is php-src 8.5.10's, measured: leading whitespace, one optional sign, integer
/// digits, an optional `.` with fraction digits, and an exponent `e`/`E` with an optional
/// sign and at least one digit. At least one digit is required overall (`.` alone, `+` alone,
/// `INF`, `NAN` answer null — php does NOT scan the inf/nan words here, unlike the cast, so
/// the prefix this scanner hands over never starts with those letters). The exponent is
/// consumed ONLY when complete: `1e` scans as 1.0 and leaves the cursor on the `e`, while
/// `1e5x` scans as 100000.0 and leaves it on the `x`. `5.` scans as 5.0 and `.5` as 0.5.
///
/// The scanner walks the prefix itself because `__rt_str_to_f64` parses a whole string and
/// reports no cursor: the slice `[start, i)` it hands over is exactly the prefix php would
/// consume, so the strtod never sees a byte php would leave behind.
fn rt_scan_float() -> String {
    format!(
        r#"(func $__rt_scan_float (param $ptr i32) (param $len i32) (param $pos i32) (result i64 i32 i32)
  (local $i i32) (local $j i32) (local $c i32) (local $start i32) (local $dig i32) (local $expdig i32)
  (local.set $i (local.get $pos))
  (block $wse (loop $wsl
    (br_if $wse (i32.ge_s (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.or (i32.and (i32.ge_s (local.get $c) (i32.const 9)) (i32.le_s (local.get $c) (i32.const 13)))
             (i32.eq (local.get $c) (i32.const 32)))
      (then (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $wsl))
      (else (br $wse)))))
  (local.set $start (local.get $i))
  (if (i32.lt_s (local.get $i) (local.get $len)) (then
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.or (i32.eq (local.get $c) (i32.const 45)) (i32.eq (local.get $c) (i32.const 43)))
      (then (local.set $i (i32.add (local.get $i) (i32.const 1)))))))
  (block $ide (loop $idl
    (br_if $ide (i32.ge_s (local.get $i) (local.get $len)))
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (br_if $ide (i32.or (i32.lt_s (local.get $c) (i32.const 48)) (i32.gt_s (local.get $c) (i32.const 57))))
    (local.set $dig (i32.add (local.get $dig) (i32.const 1)))
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br $idl)))
  (if (i32.lt_s (local.get $i) (local.get $len)) (then
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.eq (local.get $c) (i32.const 46)) (then
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (block $fde (loop $fdl
        (br_if $fde (i32.ge_s (local.get $i) (local.get $len)))
        (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
        (br_if $fde (i32.or (i32.lt_s (local.get $c) (i32.const 48)) (i32.gt_s (local.get $c) (i32.const 57))))
        (local.set $dig (i32.add (local.get $dig) (i32.const 1)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $fdl)))))))
  (if (i32.eqz (local.get $dig))
    (then (return (i64.const 0) (local.get $pos) (i32.const 0))))
  ;; exponent: consumed only when e/E + optional sign + at least one digit are all there
  (if (i32.lt_s (local.get $i) (local.get $len)) (then
    (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $i))))
    (if (i32.or (i32.eq (local.get $c) (i32.const 101)) (i32.eq (local.get $c) (i32.const 69))) (then
      (local.set $j (i32.add (local.get $i) (i32.const 1)))
      (if (i32.lt_s (local.get $j) (local.get $len)) (then
        (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $j))))
        (if (i32.or (i32.eq (local.get $c) (i32.const 45)) (i32.eq (local.get $c) (i32.const 43)))
          (then (local.set $j (i32.add (local.get $j) (i32.const 1)))))))
      (block $ede (loop $edl
        (br_if $ede (i32.ge_s (local.get $j) (local.get $len)))
        (local.set $c (i32.load8_u (i32.add (local.get $ptr) (local.get $j))))
        (br_if $ede (i32.or (i32.lt_s (local.get $c) (i32.const 48)) (i32.gt_s (local.get $c) (i32.const 57))))
        (local.set $expdig (i32.add (local.get $expdig) (i32.const 1)))
        (local.set $j (i32.add (local.get $j) (i32.const 1)))
        (br $edl)))
      (if (i32.gt_s (local.get $expdig) (i32.const 0))
        (then (local.set $i (local.get $j))))))))
  ;; parse exactly the prefix php would consume; the bits land in this module's scanf scratch
  (call $__rt_str_to_f64
    (i32.add (local.get $ptr) (local.get $start))
    (i32.sub (local.get $i) (local.get $start))
    (i32.add (global.get $__float_scratch) (i32.const {bits}))
    (global.get $__float_scratch))
  (i64.load (i32.add (global.get $__float_scratch) (i32.const {bits}))) (local.get $i) (i32.const 1))
"#,
        bits = SCAN_FLOAT_BITS
    )
}

/// One step of a `fscanf` format, settled when the module is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanConversion {
    /// `%s` — the next whitespace-delimited run, as a string cell.
    Str,
    /// `%d` — an optional sign and a run of digits, as an int cell (saturating).
    Int,
    /// `%f`, `%e`, `%g` — php scans all three as a double; the field is a float cell.
    Float,
}

/// Parses a `fscanf` format into its conversions, or says why it cannot.
///
/// `%s`, `%d`, `%f`, `%e` and `%g` are served, each by its own scanner, so two conversions
/// with no whitespace between them are fine: php ends each field where its own syntax ends
/// and so does every scanner here. A LITERAL character in the format still has to match the
/// input exactly, and a width or any other conversion changes what a field is — both are
/// refused rather than approximated, because a format this pair cannot honour would answer
/// the wrong fields rather than fail.
pub(super) fn parse_scan_format(format: &str) -> Result<Vec<ScanConversion>, String> {
    let bytes = format.as_bytes();
    let mut conversions = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte != b'%' {
            return Err(format!(
                "a literal {:?} in the format has to match the input, which is not lowered",
                byte as char
            ));
        }
        index += 1;
        let Some(conversion) = bytes.get(index) else {
            return Err("the format ends in a bare `%`".to_string());
        };
        conversions.push(match conversion {
            b's' => ScanConversion::Str,
            b'd' => ScanConversion::Int,
            b'f' | b'e' | b'g' => ScanConversion::Float,
            other => {
                return Err(format!(
                    "%{} is not one of the conversions this target scans (only %s %d %f %e %g)",
                    *other as char
                ))
            }
        });
        index += 1;
    }
    if conversions.is_empty() {
        return Err("the format has no conversions".to_string());
    }
    Ok(conversions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::RuntimeFnId;

    /// The format parser admits exactly what the emitted steps can honour.
    ///
    /// Refusing is still the point for what no scanner lowers. A width (`%5s`) or a literal
    /// separator (`%d,%d`) changes where a field ENDS in ways no scanner here reproduces — so
    /// accepting either would answer the wrong fields rather than fail, which is the one
    /// outcome worth preventing. `%e` and `%g` join `%f` because php scans all three as a
    /// double and this target parses a double one way. Conversions with no whitespace between
    /// them are served: each scanner ends its field where its own syntax ends, which is
    /// php's rule (`%d%s` over `12abc` is 12 and `abc`, measured on 8.5.10).
    #[test]
    fn the_scan_format_admits_only_what_the_scanners_can_split() {
        // Both halves of the round trip are served, and they are each other's reason to exist:
        // the example writes rows with one and reads them back with the other.
        for target in [RuntimeFnId::Fprintf, RuntimeFnId::Fscanf] {
            assert!(
                crate::codegen_wasm::capability::runtime_function_is_supported(target),
                "{target:?} must be supported on this target"
            );
        }

        use ScanConversion::{Float, Int, Str};
        assert_eq!(parse_scan_format("%s %s %s"), Ok(vec![Str, Str, Str]));
        assert_eq!(parse_scan_format("  %s\t%s\n"), Ok(vec![Str, Str]));
        assert_eq!(parse_scan_format("%s %d %f"), Ok(vec![Str, Int, Float]));
        assert_eq!(
            parse_scan_format("%d %e %g"),
            Ok(vec![Int, Float, Float])
        );
        // Adjacent conversions: each scanner knows where its own field ends.
        assert_eq!(parse_scan_format("%d%s"), Ok(vec![Int, Str]));
        assert_eq!(parse_scan_format("%s%d%f"), Ok(vec![Str, Int, Float]));

        for refused in [
            "%5s", "%c", "%x", "%d,%d", "plain %d", "%", "", "%%", "%s %",
        ] {
            assert!(
                parse_scan_format(refused).is_err(),
                "{refused:?} must be refused rather than approximated"
            );
        }
    }
}

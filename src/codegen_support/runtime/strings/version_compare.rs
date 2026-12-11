//! Purpose:
//! Emits the `__rt_version_compare` and `__rt_version_compare_op` runtime helpers for the
//! PHP `version_compare` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - `__rt_version_compare`: AArch64 `x1`/`x2` and `x3`/`x4` = the two versions, result
//!   -1, 0 or 1 in `x0`; x86_64 `rdi`/`rsi` and `rdx`/`rcx`, result in `rax`.
//! - It is php-src's `php_version_compare()`. Both operands are C strings there, so each
//!   stops at its first NUL byte. An empty operand sorts before a non-empty one. Otherwise
//!   each is canonicalized into a heap workspace (`-`, `_`, `+` and every other
//!   non-alphanumeric byte become one `.`, and a `.` is inserted between a digit and a
//!   non-digit, and a trailing `.` is dropped), except that a version opening with `#` is
//!   taken as written. Segments are then compared pairwise: two numbers by the value `strtol`
//!   reads, which saturates at `PHP_INT_MAX`, so two numbers too large for 64 bits compare
//!   equal (PHP 8.5; php-src master compares the digit runs instead), two names by the
//!   special-form order (`dev` < `alpha`/`a` <
//!   `beta`/`b` < `RC`/`rc` < `#` < `pl`/`p`, anything else below all of them), and a
//!   number against a name as `#` against that name.
//! - When one side runs out of segments, a numeric next segment on the other side wins;
//!   a named one is decided by comparing that remainder with `#N#` (in the operands' own
//!   order), which php-src does by calling itself, and so does this helper.
//! - `__rt_version_compare_op`: AArch64 `x0` = comparison, `x1`/`x2` = operator, result in
//!   `x0`; x86_64 `rdi` = comparison, `rax`/`rdx` = operator, result in `rax`. The result is
//!   0 or 1, or 2 for an unknown operator. Since PHP 8.1 a spelling matches only as a whole,
//!   bytes and length, so the abbreviations and the empty string are unknown operators.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Special version forms in php-src's lookup order, with their sort order.
const SPECIAL_FORMS: [(&[u8], i64); 10] = [
    (b"dev", 0),
    (b"alpha", 1),
    (b"a", 1),
    (b"beta", 2),
    (b"b", 2),
    (b"RC", 3),
    (b"rc", 3),
    (b"#", 4),
    (b"pl", 5),
    (b"p", 5),
];

/// Operator spellings php-src accepts, each matched exactly, with the relation it selects:
/// 0 `<`, 1 `<=`, 2 `>`, 3 `>=`, 4 `==`, 5 `!=`.
const OPERATORS: [(&[u8], usize); 14] = [
    (b"<", 0),
    (b"lt", 0),
    (b"<=", 1),
    (b"le", 1),
    (b">", 2),
    (b"gt", 2),
    (b">=", 3),
    (b"ge", 3),
    (b"==", 4),
    (b"=", 4),
    (b"eq", 4),
    (b"!=", 5),
    (b"<>", 5),
    (b"ne", 5),
];

/// The bytes `#N#` as a little-endian 32-bit word, written to the frame for the tail call.
const HASH_N_HASH: u32 = 0x0023_4E23;

/// Emits `__rt_version_compare` and `__rt_version_compare_op` for the active target.
pub fn emit_version_compare(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_version_compare_linux_x86_64(emitter);
        emit_version_compare_op_linux_x86_64(emitter);
        return;
    }
    emit_version_compare_aarch64(emitter);
    emit_version_compare_op_aarch64(emitter);
}

/// Emits the AArch64 `__rt_version_compare` helper and its three leaf routines.
///
/// Callee-saved registers held across calls: `x19`/`x20` = segment cursors of the two
/// canonical versions, `x21`/`x22` = whether the last segment of each ended at a `.`,
/// `x23` = end of the second canonical version, `x24` = end of the first.
fn emit_version_compare_aarch64(e: &mut Emitter) {
    let p = "__rt_version_compare";
    e.blank();
    e.comment("--- runtime: version_compare ---");
    e.label_global(p);

    // -- both operands are C strings: stop each at its first NUL byte --
    e.instruction("mov x9, #0");                                                // scan index of the first version
    e.label(&format!("{p}_len1"));
    e.instruction("cmp x9, x2");                                                // was the whole first version scanned?
    e.instruction(&format!("b.hs {p}_len1_done"));                              // keep its full length
    e.instruction("ldrb w10, [x1, x9]");                                        // load one byte
    e.instruction(&format!("cbz w10, {p}_len1_done"));                          // a NUL byte ends the version
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_len1"));                                      // keep scanning
    e.label(&format!("{p}_len1_done"));
    e.instruction("mov x2, x9");                                                // effective length of the first version
    e.instruction("mov x9, #0");                                                // scan index of the second version
    e.label(&format!("{p}_len2"));
    e.instruction("cmp x9, x4");                                                // was the whole second version scanned?
    e.instruction(&format!("b.hs {p}_len2_done"));                              // keep its full length
    e.instruction("ldrb w10, [x3, x9]");                                        // load one byte
    e.instruction(&format!("cbz w10, {p}_len2_done"));                          // a NUL byte ends the version
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_len2"));                                      // keep scanning
    e.label(&format!("{p}_len2_done"));
    e.instruction("mov x4, x9");                                                // effective length of the second version

    // -- an empty version sorts before a non-empty one --
    e.instruction(&format!("cbnz x2, {p}_first_present"));                      // is the first version empty?
    e.instruction("cmp x4, #0");                                                // is the second one empty too?
    e.instruction("csetm x0, ne");                                              // equal when both are empty, otherwise the first is lower
    e.instruction("ret");                                                       // no workspace was needed
    e.label(&format!("{p}_first_present"));
    e.instruction(&format!("cbnz x4, {p}_both"));                               // is the second version empty?
    e.instruction("mov x0, #1");                                                // a non-empty version is higher than an empty one
    e.instruction("ret");                                                       // no workspace was needed

    // -- canonicalize both versions into one heap workspace --
    e.label(&format!("{p}_both"));
    e.instruction("sub sp, sp, #112");                                          // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #96]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #96");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp, #48]");                                   // preserve the segment cursors' registers
    e.instruction("stp x21, x22, [sp, #64]");                                   // preserve the separator flags' registers
    e.instruction("stp x23, x24, [sp, #80]");                                   // preserve the end pointers' registers
    e.instruction("stp x1, x2, [sp]");                                          // save the first version across the allocation
    e.instruction("stp x3, x4, [sp, #16]");                                     // save the second version across the allocation
    e.instruction("add x0, x2, x4");                                            // combined source length
    e.instruction("lsl x0, x0, #1");                                            // a canonical version is at most twice its source
    e.instruction("add x0, x0, #16");                                           // room for both terminators
    e.instruction("bl __rt_heap_alloc");                                        // allocate the workspace
    e.instruction("str x0, [sp, #32]");                                         // keep it for the release
    e.instruction("mov x19, x0");                                               // the first canonical version opens the workspace
    e.instruction("mov x5, x0");                                                // destination cursor
    e.instruction("ldp x1, x2, [sp]");                                          // reload the first version
    e.instruction(&format!("bl {p}_canon"));                                    // canonicalize it
    e.instruction("mov x20, x5");                                               // the second canonical version follows the first terminator
    e.instruction("sub x24, x5, #1");                                           // terminator of the first canonical version
    e.instruction("ldp x1, x2, [sp, #16]");                                     // reload the second version
    e.instruction(&format!("bl {p}_canon"));                                    // canonicalize it
    e.instruction("sub x23, x5, #1");                                           // terminator of the second canonical version
    e.instruction("mov x21, #1");                                               // php-src starts with both separator pointers set
    e.instruction("mov x22, #1");                                               // so the first pair is always compared

    // -- compare one pair of segments --
    e.label(&format!("{p}_loop"));
    e.instruction("ldrb w9, [x19]");                                            // first byte of the first segment
    e.instruction(&format!("cbz w9, {p}_tail"));                                // the first version ran out
    e.instruction("ldrb w10, [x20]");                                           // first byte of the second segment
    e.instruction(&format!("cbz w10, {p}_tail"));                               // the second version ran out
    e.instruction(&format!("cbz x21, {p}_tail"));                               // the first version had no further separator
    e.instruction(&format!("cbz x22, {p}_tail"));                               // the second version had no further separator
    e.instruction("sub w11, w9, #48");                                          // distance of the first byte from the digit zero
    e.instruction("cmp w11, #9");                                               // does the first segment open with a digit?
    e.instruction("cset w11, ls");                                              // remember it
    e.instruction("sub w12, w10, #48");                                         // distance of the second byte from the digit zero
    e.instruction("cmp w12, #9");                                               // does the second segment open with a digit?
    e.instruction("cset w12, ls");                                              // remember it
    e.instruction("and w13, w11, w12");                                         // are both numbers?
    e.instruction(&format!("cbnz w13, {p}_numeric"));                           // compare them numerically
    e.instruction("orr w13, w11, w12");                                         // is either a number?
    e.instruction(&format!("cbz w13, {p}_names"));                              // two names compare by special form
    e.instruction(&format!("cbz w11, {p}_name_number"));                        // which side holds the number?
    e.instruction("mov x0, x20");                                               // the first side is a number: classify the second
    e.instruction(&format!("bl {p}_form"));                                     // special-form order of the name
    e.instruction("mov x9, #4");                                                // a number counts as the `#` form
    e.instruction("cmp x9, x0");                                                // compare the forms
    e.instruction(&format!("b {p}_sign"));                                      // normalize the outcome
    e.label(&format!("{p}_name_number"));
    e.instruction("mov x0, x19");                                               // the second side is a number: classify the first
    e.instruction(&format!("bl {p}_form"));                                     // special-form order of the name
    e.instruction("cmp x0, #4");                                                // compare it with the `#` form
    e.instruction(&format!("b {p}_sign"));                                      // normalize the outcome
    e.label(&format!("{p}_names"));
    e.instruction("mov x0, x19");                                               // classify the first name
    e.instruction(&format!("bl {p}_form"));                                     // special-form order of the first name
    e.instruction("str x0, [sp, #40]");                                         // keep it across the second classification
    e.instruction("mov x0, x20");                                               // classify the second name
    e.instruction(&format!("bl {p}_form"));                                     // special-form order of the second name
    e.instruction("ldr x9, [sp, #40]");                                         // reload the first order
    e.instruction("cmp x9, x0");                                                // compare the forms
    e.instruction(&format!("b {p}_sign"));                                      // normalize the outcome
    e.label(&format!("{p}_numeric"));
    e.instruction("mov x0, x19");                                               // first number
    e.instruction("mov x1, x20");                                               // second number
    e.instruction(&format!("bl {p}_numcmp"));                                   // compare the two digit runs
    e.instruction(&format!("cbnz x0, {p}_done"));                               // the first difference decides
    e.instruction(&format!("b {p}_step"));                                      // equal numbers: step to the next pair
    e.label(&format!("{p}_sign"));
    e.instruction("cset x0, gt");                                               // 1 when the first side is higher
    e.instruction("csinv x0, x0, xzr, ge");                                     // -1 when it is lower
    e.instruction(&format!("cbnz x0, {p}_done"));                               // the first difference decides

    // -- step both cursors past their segment --
    e.label(&format!("{p}_step"));
    e.instruction("mov x9, x19");                                               // scan the first segment
    e.label(&format!("{p}_seg1"));
    e.instruction("ldrb w10, [x9]");                                            // load one byte
    e.instruction(&format!("cbz w10, {p}_seg1_last"));                          // the version ends inside this segment
    e.instruction("cmp w10, #46");                                              // is it the separator?
    e.instruction(&format!("b.eq {p}_seg1_dot"));                               // the next segment follows it
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_seg1"));                                      // keep scanning
    e.label(&format!("{p}_seg1_dot"));
    e.instruction("add x19, x9, #1");                                           // the next segment starts after the separator
    e.instruction("mov x21, #1");                                               // a separator was found
    e.instruction(&format!("b {p}_seg2_start"));                                // step the second cursor
    e.label(&format!("{p}_seg1_last"));
    e.instruction("mov x21, #0");                                               // no separator: the cursor stays on the last segment
    e.label(&format!("{p}_seg2_start"));
    e.instruction("mov x9, x20");                                               // scan the second segment
    e.label(&format!("{p}_seg2"));
    e.instruction("ldrb w10, [x9]");                                            // load one byte
    e.instruction(&format!("cbz w10, {p}_seg2_last"));                          // the version ends inside this segment
    e.instruction("cmp w10, #46");                                              // is it the separator?
    e.instruction(&format!("b.eq {p}_seg2_dot"));                               // the next segment follows it
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_seg2"));                                      // keep scanning
    e.label(&format!("{p}_seg2_dot"));
    e.instruction("add x20, x9, #1");                                           // the next segment starts after the separator
    e.instruction("mov x22, #1");                                               // a separator was found
    e.instruction(&format!("b {p}_loop"));                                      // compare the next pair
    e.label(&format!("{p}_seg2_last"));
    e.instruction("mov x22, #0");                                               // no separator: the cursor stays on the last segment
    e.instruction(&format!("b {p}_loop"));                                      // the loop test ends the walk

    // -- every compared pair was equal: the side with segments left decides --
    e.label(&format!("{p}_tail"));
    e.instruction(&format!("cbz x21, {p}_tail_second"));                        // did the first version have more segments?
    e.instruction("ldrb w9, [x19]");                                            // first byte of its next segment
    e.instruction("sub w9, w9, #48");                                           // distance from the digit zero
    e.instruction("cmp w9, #9");                                                // is it a number?
    e.instruction(&format!("b.hi {p}_tail_first_name"));                        // a name needs the `#N#` comparison
    e.instruction("mov x0, #1");                                                // an extra number makes the first version higher
    e.instruction(&format!("b {p}_done"));                                      // release the workspace
    e.label(&format!("{p}_tail_first_name"));
    e.instruction(&format!("mov w9, #{}", HASH_N_HASH & 0xFFFF));               // low half of the `#N#` bytes
    e.instruction(&format!("movk w9, #{}, lsl #16", HASH_N_HASH >> 16));        // high half of the `#N#` bytes
    e.instruction("str w9, [sp, #40]");                                         // materialize `#N#` in the frame
    e.instruction("mov x1, x19");                                               // the remainder of the first version is the first operand
    e.instruction("sub x2, x24, x19");                                          // its length
    e.instruction("add x3, sp, #40");                                           // `#N#` is the second operand
    e.instruction("mov x4, #3");                                                // its length
    e.instruction(&format!("bl {p}"));                                          // compare them the way php-src recurses
    e.instruction(&format!("b {p}_done"));                                      // release the workspace
    e.label(&format!("{p}_tail_second"));
    e.instruction(&format!("cbz x22, {p}_equal"));                              // neither side has more segments
    e.instruction("ldrb w9, [x20]");                                            // first byte of the second version's next segment
    e.instruction("sub w9, w9, #48");                                           // distance from the digit zero
    e.instruction("cmp w9, #9");                                                // is it a number?
    e.instruction(&format!("b.hi {p}_tail_second_name"));                       // a name needs the `#N#` comparison
    e.instruction("mov x0, #-1");                                               // an extra number makes the second version higher
    e.instruction(&format!("b {p}_done"));                                      // release the workspace
    e.label(&format!("{p}_tail_second_name"));
    e.instruction(&format!("mov w9, #{}", HASH_N_HASH & 0xFFFF));               // low half of the `#N#` bytes
    e.instruction(&format!("movk w9, #{}, lsl #16", HASH_N_HASH >> 16));        // high half of the `#N#` bytes
    e.instruction("str w9, [sp, #40]");                                         // materialize `#N#` in the frame
    e.instruction("add x1, sp, #40");                                           // `#N#` is the first operand
    e.instruction("mov x2, #3");                                                // its length
    e.instruction("mov x3, x20");                                               // the remainder of the second version is the second operand
    e.instruction("sub x4, x23, x20");                                          // its length
    e.instruction(&format!("bl {p}"));                                          // compare them the way php-src recurses
    e.instruction(&format!("b {p}_done"));                                      // release the workspace
    e.label(&format!("{p}_equal"));
    e.instruction("mov x0, #0");                                                // the versions are equal

    e.label(&format!("{p}_done"));
    e.instruction("mov x19, x0");                                               // keep the result across the release
    e.instruction("ldr x0, [sp, #32]");                                         // the workspace
    e.instruction("bl __rt_heap_free");                                         // release it
    e.instruction("mov x0, x19");                                               // return the comparison
    e.instruction("ldp x19, x20, [sp, #48]");                                   // restore the segment cursors' registers
    e.instruction("ldp x21, x22, [sp, #64]");                                   // restore the separator flags' registers
    e.instruction("ldp x23, x24, [sp, #80]");                                   // restore the end pointers' registers
    e.instruction("ldp x29, x30, [sp, #96]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #112");                                          // release the helper frame
    e.instruction("ret");                                                       // return to the caller

    // -- leaf: canonicalize x1/x2 (never empty) at x5, leaving x5 after the terminator --
    e.label(&format!("{p}_canon"));
    e.instruction("ldrb w6, [x1]");                                             // first byte, also the previous source byte
    e.instruction("cmp w6, #35");                                               // does the version open with a hash?
    e.instruction(&format!("b.eq {p}_canon_raw"));                              // then it is taken as written
    e.instruction("add x7, x1, x2");                                            // source end
    e.instruction("strb w6, [x5], #1");                                         // the first byte is copied unchanged
    e.instruction("add x1, x1, #1");                                            // consume it
    e.label(&format!("{p}_canon_loop"));
    e.instruction("cmp x1, x7");                                                // was every source byte consumed?
    e.instruction(&format!("b.hs {p}_canon_end"));                              // terminate the canonical version
    e.instruction("ldrb w8, [x1], #1");                                         // current source byte
    e.instruction("ldurb w9, [x5, #-1]");                                       // last canonical byte written
    e.instruction("cmp w8, #45");                                               // is it a dash?
    e.instruction(&format!("b.eq {p}_canon_dot"));                              // separators become one dot
    e.instruction("cmp w8, #95");                                               // is it an underscore?
    e.instruction(&format!("b.eq {p}_canon_dot"));                              // separators become one dot
    e.instruction("cmp w8, #43");                                               // is it a plus?
    e.instruction(&format!("b.eq {p}_canon_dot"));                              // separators become one dot
    e.instruction("sub w10, w8, #48");                                          // distance of the current byte from the digit zero
    e.instruction("cmp w10, #9");                                               // is the current byte a digit?
    e.instruction("cset w10, ls");                                              // remember it
    e.instruction("sub w11, w6, #48");                                          // distance of the previous byte from the digit zero
    e.instruction("cmp w11, #9");                                               // was the previous byte a digit?
    e.instruction("cset w11, ls");                                              // remember it
    e.instruction(&format!("cbz w10, {p}_canon_nondigit"));                     // classify a non-digit separately
    e.instruction(&format!("cbnz w11, {p}_canon_plain"));                       // digit after digit: no boundary
    e.instruction("cmp w6, #46");                                               // digit after a dot: no boundary either
    e.instruction(&format!("b.eq {p}_canon_plain"));                            // copy it
    e.instruction(&format!("b {p}_canon_boundary"));                            // digit after a name: insert a dot
    e.label(&format!("{p}_canon_nondigit"));
    e.instruction(&format!("cbz w11, {p}_canon_plain"));                        // no digit before it: no boundary
    e.instruction("cmp w8, #46");                                               // a dot after a digit is no boundary
    e.instruction(&format!("b.eq {p}_canon_plain"));                            // handle it as a plain byte
    e.label(&format!("{p}_canon_boundary"));
    e.instruction("cmp w9, #46");                                               // does a dot already separate them?
    e.instruction(&format!("b.eq {p}_canon_boundary_copy"));                    // do not double it
    e.instruction("mov w12, #46");                                              // the separating dot
    e.instruction("strb w12, [x5], #1");                                        // insert it
    e.label(&format!("{p}_canon_boundary_copy"));
    e.instruction("strb w8, [x5], #1");                                         // php-src copies the byte after a boundary as it is
    e.instruction(&format!("b {p}_canon_next"));                                // continue with the next byte
    e.label(&format!("{p}_canon_plain"));
    e.instruction(&format!("cbnz w10, {p}_canon_copy"));                        // digits are alphanumeric
    e.instruction("orr w12, w8, #0x20");                                        // fold ASCII letters to lowercase
    e.instruction("sub w12, w12, #97");                                         // distance from the letter a
    e.instruction("cmp w12, #25");                                              // is it a letter?
    e.instruction(&format!("b.hi {p}_canon_dot"));                              // every other byte becomes one dot
    e.label(&format!("{p}_canon_copy"));
    e.instruction("strb w8, [x5], #1");                                         // copy the alphanumeric byte
    e.instruction(&format!("b {p}_canon_next"));                                // continue with the next byte
    e.label(&format!("{p}_canon_dot"));
    e.instruction("cmp w9, #46");                                               // was a dot just written?
    e.instruction(&format!("b.eq {p}_canon_next"));                             // dots never repeat
    e.instruction("mov w12, #46");                                              // the separating dot
    e.instruction("strb w12, [x5], #1");                                        // write it
    e.label(&format!("{p}_canon_next"));
    e.instruction("mov w6, w8");                                                // the current byte becomes the previous one
    e.instruction(&format!("b {p}_canon_loop"));                                // canonicalize the next byte
    e.label(&format!("{p}_canon_raw"));
    e.instruction(&format!("cbz x2, {p}_canon_term"));                          // was every byte copied?
    e.instruction("ldrb w8, [x1], #1");                                         // load one byte
    e.instruction("strb w8, [x5], #1");                                         // copy it unchanged
    e.instruction("sub x2, x2, #1");                                            // one byte fewer to copy
    e.instruction(&format!("b {p}_canon_raw"));                                 // copy the next byte
    e.label(&format!("{p}_canon_end"));
    e.instruction("ldurb w8, [x5, #-1]");                                       // last canonical byte
    e.instruction("cmp w8, #46");                                               // is the last segment empty?
    e.instruction(&format!("b.ne {p}_canon_term"));                             // no: keep every byte
    e.instruction("sub x5, x5, #1");                                            // php-src drops a trailing dot
    e.label(&format!("{p}_canon_term"));
    e.instruction("strb wzr, [x5], #1");                                        // terminate the canonical version
    e.instruction("ret");                                                       // return the cursor after the terminator

    // -- leaf: special-form order of the name at x0, or -1 --
    e.label(&format!("{p}_form"));
    for (index, (name, order)) in SPECIAL_FORMS.iter().enumerate() {
        let next = format!("{p}_form_{index}");
        for (offset, byte) in name.iter().enumerate() {
            e.instruction(&format!("ldrb w9, [x0, #{offset}]"));                // load one byte of the name
            e.instruction(&format!("cmp w9, #{byte}"));                         // does it continue this form?
            e.instruction(&format!("b.ne {next}"));                             // try the next form
        }
        e.instruction(&format!("mov x0, #{order}"));                            // the form's sort order
        e.instruction("ret");                                                   // return it
        e.label(&next);
    }
    e.instruction("mov x0, #-1");                                               // an unknown name sorts below every form
    e.instruction("ret");                                                       // return it

    // -- leaf: compare the numbers at x0 and x1 as `strtol` reads them, -1, 0 or 1 in x0 --
    e.label(&format!("{p}_numcmp"));
    e.instruction("mov x13, #10");                                              // decimal radix
    for (source, value, tag) in [("x0", "x10", "first"), ("x1", "x11", "second")] {
        e.instruction(&format!("mov {value}, #0"));                             // value of this number
        e.label(&format!("{p}_numcmp_{tag}"));
        e.instruction(&format!("ldrb w9, [{source}], #1"));                     // next byte
        e.instruction("sub w9, w9, #48");                                       // distance from the digit zero
        e.instruction("cmp w9, #9");                                            // is it a digit?
        e.instruction(&format!("b.hi {p}_numcmp_{tag}_done"));                  // the number ends here
        e.instruction(&format!("umulh x12, {value}, x13"));                     // does the shift by one digit leave 64 bits?
        e.instruction(&format!("cbnz x12, {p}_numcmp_{tag}_max"));              // yes: the value saturates
        e.instruction(&format!("mul {value}, {value}, x13"));                   // shift the value by one digit
        e.instruction(&format!("adds {value}, {value}, x9"));                   // add the digit
        e.instruction(&format!("b.cs {p}_numcmp_{tag}_max"));                   // a carry saturates the value
        e.instruction(&format!("tbz {value}, #63, {p}_numcmp_{tag}"));          // still a signed 64-bit value: keep reading
        e.label(&format!("{p}_numcmp_{tag}_max"));
        e.instruction(&format!("mov {value}, #0x7fffffffffffffff"));            // strtol saturates at LONG_MAX
        e.label(&format!("{p}_numcmp_{tag}_done"));
    }
    e.instruction("cmp x10, x11");                                              // compare the two values
    e.label(&format!("{p}_numcmp_sign"));
    e.instruction("cset x0, gt");                                               // 1 when the first number is larger
    e.instruction("csinv x0, x0, xzr, ge");                                     // -1 when it is smaller
    e.instruction("ret");                                                       // return to the segment comparison
}

/// Emits the AArch64 `__rt_version_compare_op` helper.
fn emit_version_compare_op_aarch64(e: &mut Emitter) {
    let p = "__rt_version_compare_op";
    e.blank();
    e.comment("--- runtime: version_compare operator ---");
    e.label_global(p);
    for (index, (spelling, relation)) in OPERATORS.iter().enumerate() {
        let next = format!("{p}_next_{index}");
        e.instruction(&format!("cmp x2, #{}", spelling.len()));                 // is the operator as long as this spelling?
        e.instruction(&format!("b.ne {next}"));                                 // try the next spelling
        for (offset, byte) in spelling.iter().enumerate() {
            e.instruction(&format!("ldrb w9, [x1, #{offset}]"));                // load one operator byte
            e.instruction(&format!("cmp w9, #{byte}"));                         // does it match the spelling?
            e.instruction(&format!("b.ne {next}"));                             // try the next spelling
        }
        e.instruction(&format!("b {p}_rel_{relation}"));                        // apply the relation
        e.label(&next);
    }
    e.instruction("mov x0, #2");                                                // no spelling matched: report the invalid operator
    e.instruction("ret");                                                       // the caller raises the ValueError
    for (relation, (compare, condition)) in [
        ("cmn x0, #1", "eq"),
        ("cmp x0, #1", "ne"),
        ("cmp x0, #1", "eq"),
        ("cmn x0, #1", "ne"),
        ("cmp x0, #0", "eq"),
        ("cmp x0, #0", "ne"),
    ]
    .iter()
    .enumerate()
    {
        e.label(&format!("{p}_rel_{relation}"));
        e.instruction(compare);                                                 // test the comparison against the relation's pivot
        e.instruction(&format!("cset x0, {condition}"));                        // 1 when the relation holds
        e.instruction("ret");                                                   // return the boolean
    }
}

/// Emits the x86_64 SysV `__rt_version_compare` helper and its three leaf routines.
///
/// Callee-saved registers held across calls: `rbx`/`r12` = segment cursors of the two
/// canonical versions, `r13`/`r14` = whether the last segment of each ended at a `.`,
/// `r15` = end of the second canonical version. The end of the first lives in the frame.
fn emit_version_compare_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_version_compare";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: version_compare ---");
    e.label_global(p);

    // -- both operands are C strings: stop each at its first NUL byte --
    e.instruction("xor eax, eax");                                              // scan index of the first version
    e.label(&format!("{p}_len1{x}"));
    e.instruction("cmp rax, rsi");                                              // was the whole first version scanned?
    e.instruction(&format!("jae {p}_len1_done{x}"));                            // keep its full length
    e.instruction("cmp BYTE PTR [rdi + rax], 0");                               // does a NUL byte end the version?
    e.instruction(&format!("je {p}_len1_done{x}"));                             // stop there
    e.instruction("add rax, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_len1{x}"));                                 // keep scanning
    e.label(&format!("{p}_len1_done{x}"));
    e.instruction("mov rsi, rax");                                              // effective length of the first version
    e.instruction("xor eax, eax");                                              // scan index of the second version
    e.label(&format!("{p}_len2{x}"));
    e.instruction("cmp rax, rcx");                                              // was the whole second version scanned?
    e.instruction(&format!("jae {p}_len2_done{x}"));                            // keep its full length
    e.instruction("cmp BYTE PTR [rdx + rax], 0");                               // does a NUL byte end the version?
    e.instruction(&format!("je {p}_len2_done{x}"));                             // stop there
    e.instruction("add rax, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_len2{x}"));                                 // keep scanning
    e.label(&format!("{p}_len2_done{x}"));
    e.instruction("mov rcx, rax");                                              // effective length of the second version

    // -- an empty version sorts before a non-empty one --
    e.instruction("test rsi, rsi");                                             // is the first version empty?
    e.instruction(&format!("jnz {p}_first_present{x}"));                        // no: check the second
    e.instruction("xor eax, eax");                                              // equal when both are empty
    e.instruction("test rcx, rcx");                                             // is the second one empty too?
    e.instruction("setne al");                                                  // otherwise the first is lower
    e.instruction("neg rax");                                                   // 0 or -1
    e.instruction("ret");                                                       // no workspace was needed
    e.label(&format!("{p}_first_present{x}"));
    e.instruction("test rcx, rcx");                                             // is the second version empty?
    e.instruction(&format!("jnz {p}_both{x}"));                                 // no: compare segment by segment
    e.instruction("mov eax, 1");                                                // a non-empty version is higher than an empty one
    e.instruction("ret");                                                       // no workspace was needed

    // -- canonicalize both versions into one heap workspace --
    e.label(&format!("{p}_both{x}"));
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the first cursor's register
    e.instruction("push r12");                                                  // preserve the second cursor's register
    e.instruction("push r13");                                                  // preserve the first separator flag's register
    e.instruction("push r14");                                                  // preserve the second separator flag's register
    e.instruction("push r15");                                                  // preserve the end pointer's register
    e.instruction("sub rsp, 56");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 48], rdi");                             // first version pointer
    e.instruction("mov QWORD PTR [rbp - 56], rsi");                             // first version length
    e.instruction("mov QWORD PTR [rbp - 64], rdx");                             // second version pointer
    e.instruction("mov QWORD PTR [rbp - 72], rcx");                             // second version length
    e.instruction("lea rax, [rsi + rcx]");                                      // combined source length
    e.instruction("lea rax, [rax * 2 + 16]");                                   // twice that, plus room for both terminators
    e.instruction("call __rt_heap_alloc");                                      // allocate the workspace
    e.instruction("mov QWORD PTR [rbp - 80], rax");                             // keep it for the release
    e.instruction("mov rbx, rax");                                              // the first canonical version opens the workspace
    e.instruction("mov rdi, rax");                                              // destination cursor
    e.instruction("mov rsi, QWORD PTR [rbp - 48]");                             // reload the first version pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 56]");                             // reload the first version length
    e.instruction(&format!("call {p}_canon{x}"));                               // canonicalize it
    e.instruction("mov r12, rdi");                                              // the second canonical version follows the first terminator
    e.instruction("lea rax, [rdi - 1]");                                        // terminator of the first canonical version
    e.instruction("mov QWORD PTR [rbp - 96], rax");                             // keep it for the tail comparison
    e.instruction("mov rsi, QWORD PTR [rbp - 64]");                             // reload the second version pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 72]");                             // reload the second version length
    e.instruction(&format!("call {p}_canon{x}"));                               // canonicalize it
    e.instruction("lea r15, [rdi - 1]");                                        // terminator of the second canonical version
    e.instruction("mov r13d, 1");                                               // php-src starts with both separator pointers set
    e.instruction("mov r14d, 1");                                               // so the first pair is always compared

    // -- compare one pair of segments --
    e.label(&format!("{p}_loop{x}"));
    e.instruction("movzx eax, BYTE PTR [rbx]");                                 // first byte of the first segment
    e.instruction("test eax, eax");                                             // did the first version run out?
    e.instruction(&format!("jz {p}_tail{x}"));                                  // decide by what is left
    e.instruction("movzx ecx, BYTE PTR [r12]");                                 // first byte of the second segment
    e.instruction("test ecx, ecx");                                             // did the second version run out?
    e.instruction(&format!("jz {p}_tail{x}"));                                  // decide by what is left
    e.instruction("test r13, r13");                                             // did the first version have a further separator?
    e.instruction(&format!("jz {p}_tail{x}"));                                  // no: decide by what is left
    e.instruction("test r14, r14");                                             // did the second version have a further separator?
    e.instruction(&format!("jz {p}_tail{x}"));                                  // no: decide by what is left
    e.instruction("sub eax, 48");                                               // distance of the first byte from the digit zero
    e.instruction("cmp eax, 9");                                                // does the first segment open with a digit?
    e.instruction("setbe al");                                                  // remember it
    e.instruction("movzx eax, al");                                             // widen the flag
    e.instruction("sub ecx, 48");                                               // distance of the second byte from the digit zero
    e.instruction("cmp ecx, 9");                                                // does the second segment open with a digit?
    e.instruction("setbe cl");                                                  // remember it
    e.instruction("movzx ecx, cl");                                             // widen the flag
    e.instruction("mov edx, eax");                                              // copy the first flag
    e.instruction("and edx, ecx");                                              // are both numbers?
    e.instruction(&format!("jnz {p}_numeric{x}"));                              // compare them numerically
    e.instruction("mov edx, eax");                                              // copy the first flag
    e.instruction("or edx, ecx");                                               // is either a number?
    e.instruction(&format!("jz {p}_names{x}"));                                 // two names compare by special form
    e.instruction("test eax, eax");                                             // which side holds the number?
    e.instruction(&format!("jz {p}_name_number{x}"));                           // the second one
    e.instruction("mov rdi, r12");                                              // the first side is a number: classify the second
    e.instruction(&format!("call {p}_form{x}"));                                // special-form order of the name
    e.instruction("mov ecx, 4");                                                // a number counts as the `#` form
    e.instruction("cmp rcx, rax");                                              // compare the forms
    e.instruction(&format!("jmp {p}_sign{x}"));                                 // normalize the outcome
    e.label(&format!("{p}_name_number{x}"));
    e.instruction("mov rdi, rbx");                                              // the second side is a number: classify the first
    e.instruction(&format!("call {p}_form{x}"));                                // special-form order of the name
    e.instruction("cmp rax, 4");                                                // compare it with the `#` form
    e.instruction(&format!("jmp {p}_sign{x}"));                                 // normalize the outcome
    e.label(&format!("{p}_names{x}"));
    e.instruction("mov rdi, rbx");                                              // classify the first name
    e.instruction(&format!("call {p}_form{x}"));                                // special-form order of the first name
    e.instruction("mov QWORD PTR [rbp - 88], rax");                             // keep it across the second classification
    e.instruction("mov rdi, r12");                                              // classify the second name
    e.instruction(&format!("call {p}_form{x}"));                                // special-form order of the second name
    e.instruction("mov rcx, QWORD PTR [rbp - 88]");                             // reload the first order
    e.instruction("cmp rcx, rax");                                              // compare the forms
    e.instruction(&format!("jmp {p}_sign{x}"));                                 // normalize the outcome
    e.label(&format!("{p}_numeric{x}"));
    e.instruction("mov rdi, rbx");                                              // first number
    e.instruction("mov rsi, r12");                                              // second number
    e.instruction(&format!("call {p}_numcmp{x}"));                              // compare the two digit runs
    e.instruction("test rax, rax");                                             // do the numbers differ?
    e.instruction(&format!("jnz {p}_done{x}"));                                 // the first difference decides
    e.instruction(&format!("jmp {p}_step{x}"));                                 // equal numbers: step to the next pair
    e.label(&format!("{p}_sign{x}"));
    e.instruction("setg al");                                                   // 1 when the first side is higher
    e.instruction("setl cl");                                                   // 1 when it is lower
    e.instruction("movzx eax, al");                                             // widen the higher flag
    e.instruction("movzx ecx, cl");                                             // widen the lower flag
    e.instruction("sub rax, rcx");                                              // -1, 0 or 1
    e.instruction(&format!("jnz {p}_done{x}"));                                 // the first difference decides

    // -- step both cursors past their segment --
    e.label(&format!("{p}_step{x}"));
    e.instruction("mov rax, rbx");                                              // scan the first segment
    e.label(&format!("{p}_seg1{x}"));
    e.instruction("movzx ecx, BYTE PTR [rax]");                                 // load one byte
    e.instruction("test ecx, ecx");                                             // does the version end inside this segment?
    e.instruction(&format!("jz {p}_seg1_last{x}"));                             // the cursor stays
    e.instruction("cmp ecx, 46");                                               // is it the separator?
    e.instruction(&format!("je {p}_seg1_dot{x}"));                              // the next segment follows it
    e.instruction("add rax, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_seg1{x}"));                                 // keep scanning
    e.label(&format!("{p}_seg1_dot{x}"));
    e.instruction("lea rbx, [rax + 1]");                                        // the next segment starts after the separator
    e.instruction("mov r13d, 1");                                               // a separator was found
    e.instruction(&format!("jmp {p}_seg2_start{x}"));                           // step the second cursor
    e.label(&format!("{p}_seg1_last{x}"));
    e.instruction("xor r13d, r13d");                                            // no separator: the cursor stays on the last segment
    e.label(&format!("{p}_seg2_start{x}"));
    e.instruction("mov rax, r12");                                              // scan the second segment
    e.label(&format!("{p}_seg2{x}"));
    e.instruction("movzx ecx, BYTE PTR [rax]");                                 // load one byte
    e.instruction("test ecx, ecx");                                             // does the version end inside this segment?
    e.instruction(&format!("jz {p}_seg2_last{x}"));                             // the cursor stays
    e.instruction("cmp ecx, 46");                                               // is it the separator?
    e.instruction(&format!("je {p}_seg2_dot{x}"));                              // the next segment follows it
    e.instruction("add rax, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_seg2{x}"));                                 // keep scanning
    e.label(&format!("{p}_seg2_dot{x}"));
    e.instruction("lea r12, [rax + 1]");                                        // the next segment starts after the separator
    e.instruction("mov r14d, 1");                                               // a separator was found
    e.instruction(&format!("jmp {p}_loop{x}"));                                 // compare the next pair
    e.label(&format!("{p}_seg2_last{x}"));
    e.instruction("xor r14d, r14d");                                            // no separator: the cursor stays on the last segment
    e.instruction(&format!("jmp {p}_loop{x}"));                                 // the loop test ends the walk

    // -- every compared pair was equal: the side with segments left decides --
    e.label(&format!("{p}_tail{x}"));
    e.instruction("test r13, r13");                                             // did the first version have more segments?
    e.instruction(&format!("jz {p}_tail_second{x}"));                           // no: look at the second
    e.instruction("movzx eax, BYTE PTR [rbx]");                                 // first byte of its next segment
    e.instruction("sub eax, 48");                                               // distance from the digit zero
    e.instruction("cmp eax, 9");                                                // is it a number?
    e.instruction(&format!("ja {p}_tail_first_name{x}"));                       // a name needs the `#N#` comparison
    e.instruction("mov eax, 1");                                                // an extra number makes the first version higher
    e.instruction(&format!("jmp {p}_done{x}"));                                 // release the workspace
    e.label(&format!("{p}_tail_first_name{x}"));
    e.instruction(&format!("mov DWORD PTR [rbp - 88], {HASH_N_HASH}"));         // materialize `#N#` in the frame
    e.instruction("mov rdi, rbx");                                              // the remainder of the first version is the first operand
    e.instruction("mov rsi, QWORD PTR [rbp - 96]");                             // its terminator
    e.instruction("sub rsi, rbx");                                              // its length
    e.instruction("lea rdx, [rbp - 88]");                                       // `#N#` is the second operand
    e.instruction("mov ecx, 3");                                                // its length
    e.instruction(&format!("call {p}"));                                        // compare them the way php-src recurses
    e.instruction(&format!("jmp {p}_done{x}"));                                 // release the workspace
    e.label(&format!("{p}_tail_second{x}"));
    e.instruction("test r14, r14");                                             // did the second version have more segments?
    e.instruction(&format!("jz {p}_equal{x}"));                                 // neither side has more
    e.instruction("movzx eax, BYTE PTR [r12]");                                 // first byte of its next segment
    e.instruction("sub eax, 48");                                               // distance from the digit zero
    e.instruction("cmp eax, 9");                                                // is it a number?
    e.instruction(&format!("ja {p}_tail_second_name{x}"));                      // a name needs the `#N#` comparison
    e.instruction("mov rax, -1");                                               // an extra number makes the second version higher
    e.instruction(&format!("jmp {p}_done{x}"));                                 // release the workspace
    e.label(&format!("{p}_tail_second_name{x}"));
    e.instruction(&format!("mov DWORD PTR [rbp - 88], {HASH_N_HASH}"));         // materialize `#N#` in the frame
    e.instruction("lea rdi, [rbp - 88]");                                       // `#N#` is the first operand
    e.instruction("mov esi, 3");                                                // its length
    e.instruction("mov rdx, r12");                                              // the remainder of the second version is the second operand
    e.instruction("mov rcx, r15");                                              // its terminator
    e.instruction("sub rcx, r12");                                              // its length
    e.instruction(&format!("call {p}"));                                        // compare them the way php-src recurses
    e.instruction(&format!("jmp {p}_done{x}"));                                 // release the workspace
    e.label(&format!("{p}_equal{x}"));
    e.instruction("xor eax, eax");                                              // the versions are equal

    e.label(&format!("{p}_done{x}"));
    e.instruction("mov rbx, rax");                                              // keep the result across the release
    e.instruction("mov rax, QWORD PTR [rbp - 80]");                             // the workspace
    e.instruction("call __rt_heap_free");                                       // release it
    e.instruction("mov rax, rbx");                                              // return the comparison
    e.instruction("add rsp, 56");                                               // release the spill slots
    e.instruction("pop r15");                                                   // restore the end pointer's register
    e.instruction("pop r14");                                                   // restore the second separator flag's register
    e.instruction("pop r13");                                                   // restore the first separator flag's register
    e.instruction("pop r12");                                                   // restore the second cursor's register
    e.instruction("pop rbx");                                                   // restore the first cursor's register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller

    // -- leaf: canonicalize rsi/rdx (never empty) at rdi, leaving rdi after the terminator --
    e.label(&format!("{p}_canon{x}"));
    e.instruction("movzx r8d, BYTE PTR [rsi]");                                 // first byte, also the previous source byte
    e.instruction("cmp r8d, 35");                                               // does the version open with a hash?
    e.instruction(&format!("je {p}_canon_raw{x}"));                             // then it is taken as written
    e.instruction("lea r9, [rsi + rdx]");                                       // source end
    e.instruction("mov BYTE PTR [rdi], r8b");                                   // the first byte is copied unchanged
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.instruction("add rsi, 1");                                                // consume it
    e.label(&format!("{p}_canon_loop{x}"));
    e.instruction("cmp rsi, r9");                                               // was every source byte consumed?
    e.instruction(&format!("jae {p}_canon_end{x}"));                            // terminate the canonical version
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // current source byte
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("cmp eax, 45");                                               // is it a dash?
    e.instruction(&format!("je {p}_canon_dot{x}"));                             // separators become one dot
    e.instruction("cmp eax, 95");                                               // is it an underscore?
    e.instruction(&format!("je {p}_canon_dot{x}"));                             // separators become one dot
    e.instruction("cmp eax, 43");                                               // is it a plus?
    e.instruction(&format!("je {p}_canon_dot{x}"));                             // separators become one dot
    e.instruction("lea ecx, [rax - 48]");                                       // distance of the current byte from the digit zero
    e.instruction("cmp ecx, 9");                                                // is the current byte a digit?
    e.instruction("setbe cl");                                                  // remember it
    e.instruction("movzx ecx, cl");                                             // widen the flag
    e.instruction("lea r10d, [r8 - 48]");                                       // distance of the previous byte from the digit zero
    e.instruction("cmp r10d, 9");                                               // was the previous byte a digit?
    e.instruction("setbe r10b");                                                // remember it
    e.instruction("movzx r10d, r10b");                                          // widen the flag
    e.instruction("test ecx, ecx");                                             // is the current byte a digit?
    e.instruction(&format!("jz {p}_canon_nondigit{x}"));                        // classify a non-digit separately
    e.instruction("test r10d, r10d");                                           // digit after digit?
    e.instruction(&format!("jnz {p}_canon_plain{x}"));                          // no boundary
    e.instruction("cmp r8d, 46");                                               // digit after a dot?
    e.instruction(&format!("je {p}_canon_plain{x}"));                           // no boundary either
    e.instruction(&format!("jmp {p}_canon_boundary{x}"));                       // digit after a name: insert a dot
    e.label(&format!("{p}_canon_nondigit{x}"));
    e.instruction("test r10d, r10d");                                           // was the previous byte a digit?
    e.instruction(&format!("jz {p}_canon_plain{x}"));                           // no: no boundary
    e.instruction("cmp eax, 46");                                               // a dot after a digit is no boundary
    e.instruction(&format!("je {p}_canon_plain{x}"));                           // handle it as a plain byte
    e.label(&format!("{p}_canon_boundary{x}"));
    e.instruction("cmp BYTE PTR [rdi - 1], 46");                                // does a dot already separate them?
    e.instruction(&format!("je {p}_canon_boundary_copy{x}"));                   // do not double it
    e.instruction("mov BYTE PTR [rdi], 46");                                    // insert the separating dot
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.label(&format!("{p}_canon_boundary_copy{x}"));
    e.instruction("mov BYTE PTR [rdi], al");                                    // php-src copies the byte after a boundary as it is
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.instruction(&format!("jmp {p}_canon_next{x}"));                           // continue with the next byte
    e.label(&format!("{p}_canon_plain{x}"));
    e.instruction("test ecx, ecx");                                             // digits are alphanumeric
    e.instruction(&format!("jnz {p}_canon_copy{x}"));                           // copy the digit
    e.instruction("mov r11d, eax");                                             // copy the current byte
    e.instruction("or r11d, 0x20");                                             // fold ASCII letters to lowercase
    e.instruction("sub r11d, 97");                                              // distance from the letter a
    e.instruction("cmp r11d, 25");                                              // is it a letter?
    e.instruction(&format!("ja {p}_canon_dot{x}"));                             // every other byte becomes one dot
    e.label(&format!("{p}_canon_copy{x}"));
    e.instruction("mov BYTE PTR [rdi], al");                                    // copy the alphanumeric byte
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.instruction(&format!("jmp {p}_canon_next{x}"));                           // continue with the next byte
    e.label(&format!("{p}_canon_dot{x}"));
    e.instruction("cmp BYTE PTR [rdi - 1], 46");                                // was a dot just written?
    e.instruction(&format!("je {p}_canon_next{x}"));                            // dots never repeat
    e.instruction("mov BYTE PTR [rdi], 46");                                    // write the separating dot
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.label(&format!("{p}_canon_next{x}"));
    e.instruction("mov r8d, eax");                                              // the current byte becomes the previous one
    e.instruction(&format!("jmp {p}_canon_loop{x}"));                           // canonicalize the next byte
    e.label(&format!("{p}_canon_raw{x}"));
    e.instruction("test rdx, rdx");                                             // was every byte copied?
    e.instruction(&format!("jz {p}_canon_term{x}"));                            // terminate the copy
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load one byte
    e.instruction("mov BYTE PTR [rdi], al");                                    // copy it unchanged
    e.instruction("add rsi, 1");                                                // advance the source cursor
    e.instruction("add rdi, 1");                                                // advance the destination cursor
    e.instruction("sub rdx, 1");                                                // one byte fewer to copy
    e.instruction(&format!("jmp {p}_canon_raw{x}"));                            // copy the next byte
    e.label(&format!("{p}_canon_end{x}"));
    e.instruction("cmp BYTE PTR [rdi - 1], 46");                                // is the last segment empty?
    e.instruction(&format!("jne {p}_canon_term{x}"));                           // no: keep every byte
    e.instruction("sub rdi, 1");                                                // php-src drops a trailing dot
    e.label(&format!("{p}_canon_term{x}"));
    e.instruction("mov BYTE PTR [rdi], 0");                                     // terminate the canonical version
    e.instruction("add rdi, 1");                                                // leave the cursor after the terminator
    e.instruction("ret");                                                       // return to the caller

    // -- leaf: special-form order of the name at rdi, or -1 --
    e.label(&format!("{p}_form{x}"));
    for (index, (name, order)) in SPECIAL_FORMS.iter().enumerate() {
        let next = format!("{p}_form_{index}{x}");
        for (offset, byte) in name.iter().enumerate() {
            e.instruction(&format!("cmp BYTE PTR [rdi + {offset}], {byte}"));   // does this byte continue the form?
            e.instruction(&format!("jne {next}"));                              // try the next form
        }
        e.instruction(&format!("mov eax, {order}"));                            // the form's sort order
        e.instruction("ret");                                                   // return it
        e.label(&next);
    }
    e.instruction("mov rax, -1");                                               // an unknown name sorts below every form
    e.instruction("ret");                                                       // return it

    // -- leaf: compare the numbers at rdi and rsi as `strtol` reads them, -1, 0 or 1 in rax --
    e.label(&format!("{p}_numcmp{x}"));
    for (source, value, tag) in [("rdi", "r8", "first"), ("rsi", "r9", "second")] {
        e.instruction(&format!("xor {value}d, {value}d"));                      // value of this number
        e.label(&format!("{p}_numcmp_{tag}{x}"));
        e.instruction(&format!("movzx eax, BYTE PTR [{source}]"));              // next byte
        e.instruction(&format!("add {source}, 1"));                             // consume it
        e.instruction("sub eax, 48");                                           // distance from the digit zero
        e.instruction("cmp eax, 9");                                            // is it a digit?
        e.instruction(&format!("ja {p}_numcmp_{tag}_done{x}"));                 // the number ends here
        e.instruction(&format!("imul {value}, {value}, 10"));                   // shift the value by one digit
        e.instruction(&format!("jo {p}_numcmp_{tag}_max{x}"));                  // an overflow saturates the value
        e.instruction(&format!("add {value}, rax"));                            // add the digit
        e.instruction(&format!("jno {p}_numcmp_{tag}{x}"));                     // still a signed 64-bit value: keep reading
        e.label(&format!("{p}_numcmp_{tag}_max{x}"));
        e.instruction(&format!("movabs {value}, 9223372036854775807"));         // strtol saturates at LONG_MAX
        e.label(&format!("{p}_numcmp_{tag}_done{x}"));
    }
    e.instruction("cmp r8, r9");                                                // compare the two values
    e.label(&format!("{p}_numcmp_sign{x}"));
    e.instruction("setg al");                                                   // 1 when the first number is larger
    e.instruction("setl cl");                                                   // 1 when it is smaller
    e.instruction("movzx eax, al");                                             // widen the larger flag
    e.instruction("movzx ecx, cl");                                             // widen the smaller flag
    e.instruction("sub rax, rcx");                                              // -1 or 1
    e.instruction("ret");                                                       // return to the segment comparison
}

/// Emits the x86_64 SysV `__rt_version_compare_op` helper.
fn emit_version_compare_op_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_version_compare_op";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: version_compare operator ---");
    e.label_global(p);
    for (index, (spelling, relation)) in OPERATORS.iter().enumerate() {
        let next = format!("{p}_next_{index}{x}");
        e.instruction(&format!("cmp rdx, {}", spelling.len()));                 // is the operator as long as this spelling?
        e.instruction(&format!("jne {next}"));                                  // try the next spelling
        for (offset, byte) in spelling.iter().enumerate() {
            e.instruction(&format!("cmp BYTE PTR [rax + {offset}], {byte}"));   // does this byte match the spelling?
            e.instruction(&format!("jne {next}"));                              // try the next spelling
        }
        e.instruction(&format!("jmp {p}_rel_{relation}{x}"));                   // apply the relation
        e.label(&next);
    }
    e.instruction("mov eax, 2");                                                // no spelling matched: report the invalid operator
    e.instruction("ret");                                                       // the caller raises the ValueError
    for (relation, (pivot, set)) in [
        (-1, "sete"),
        (1, "setne"),
        (1, "sete"),
        (-1, "setne"),
        (0, "sete"),
        (0, "setne"),
    ]
    .iter()
    .enumerate()
    {
        e.label(&format!("{p}_rel_{relation}{x}"));
        e.instruction("xor eax, eax");                                          // clear the result
        e.instruction(&format!("cmp rdi, {pivot}"));                            // test the comparison against the relation's pivot
        e.instruction(&format!("{set} al"));                                    // 1 when the relation holds
        e.instruction("ret");                                                   // return the boolean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit the recursion, every special form and every operator.
    #[test]
    fn version_compare_is_emitted_on_all_targets() {
        assert_eq!(&HASH_N_HASH.to_le_bytes()[..3], b"#N#");
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_version_compare(&mut emitter);
            let assembly = emitter.output();
            let recursion = if name == "linux-x86_64" { " call __rt_version_compare\n" } else { " bl __rt_version_compare\n" };
            assert_eq!(assembly.matches(recursion).count(), 2, "{name}");
            assert!(assembly.contains("__rt_version_compare_form_9"), "{name}");
            assert!(assembly.contains("__rt_version_compare_op_next_13"), "{name}");
            assert!(assembly.contains("__rt_version_compare_numcmp_sign"), "{name}");
            assert_eq!(assembly.matches("__rt_heap_alloc").count(), 1, "{name}");
        }
    }
}

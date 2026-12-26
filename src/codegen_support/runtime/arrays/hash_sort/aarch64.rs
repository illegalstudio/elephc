//! Purpose:
//! Emits the AArch64 stable linked-list merge sort used by hash-backed PHP arrays.
//!
//! Called from:
//! - `super::emit_hash_sort()` when the compilation target is AArch64.
//!
//! Key details:
//! - The bottom-up merge sort relinks only entry `prev`/`next` indices and uses no heap
//!   allocation, preserving bucket addresses, payload ownership, and COW boundaries.
//! - Equal operands are always taken from the left run, preserving PHP 8 sort stability.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::sentinels::NULL_SENTINEL;

/// Emits the AArch64 entry stubs, merge-sort engine, comparator, and operand reader.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_entry_points(emitter);
    emit_sort_links(emitter);
    emit_compare_entries(emitter);
    emit_sort_triple(emitter);
}

/// Emits the four entry stubs that select a mode and tail-branch into the shared engine.
///
/// A value sort knows its whole mode word at emit time. A key sort carries PHP's `$flags` in
/// `x1`, so its stub only picks the direction and lets the shared resolver fold the flag word
/// into the same register before the engine sees it.
fn emit_entry_points(emitter: &mut Emitter) {
    for (label, mode, description) in super::value_entry_points() {
        super::emit_user_sort_entry(emitter, label, mode | super::MODE_STAGED, description);
    }
    for (label, mode, description) in super::flagged_entry_points() {
        super::emit_user_sort_entry(emitter, label, mode, description);
    }
    for (label, mode, description) in super::key_entry_points() {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {} ({}) ---", label, description));
        emitter.label_global(label);
        emitter.instruction(&format!("mov x2, #{}", mode));                     // select the key-sort direction
        emitter.instruction("b __rt_hash_key_sort_enter");                      // resolve PHP $flags into the mode word
    }
    super::emit_user_sort_entry(
        emitter,
        "__rt_hash_uasort",
        super::MODE_USER_VALUE,
        "sort a hash by a user value comparator",
    );
    super::emit_user_sort_entry(
        emitter,
        "__rt_hash_uksort",
        super::MODE_USER_KEY,
        "sort a hash by a user key comparator",
    );
    super::emit_user_sort_entry(
        emitter,
        "__rt_hash_uksort_boxed",
        super::MODE_USER_KEY_BOXED,
        "sort a mixed-key hash by a user key comparator over boxed keys",
    );
    emitter.blank();
    emitter.comment("--- runtime: hash_natsort (natural order of integer values) ---");
    emitter.label_global("__rt_hash_natsort");
    emitter.instruction(&format!("mov x1, #{}", super::MODE_VALUE_ASCENDING | 8)); // value sort using decimal natural order
    emitter.instruction("b __rt_hash_sort_links");                              // enter the shared relinking engine
    emit_key_sort_entry(emitter);
}

/// Emits the shared key-sort prologue that resolves PHP's `$flags` into a comparator selector.
///
/// PHP picks the comparator from `$flags & ~SORT_FLAG_CASE`, and every value outside the four
/// it recognizes, including `3`, `4` and `999`, falls back to `SORT_REGULAR` rather than
/// raising. The resolution happens once per call rather than once per comparison, and it is a
/// straight-line `csel` chain so the stub stays a tail branch with no frame of its own.
fn emit_key_sort_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_key_sort_enter (resolve PHP sort flags) ---");
    emitter.label_global("__rt_hash_key_sort_enter");
    emitter.instruction("mov x9, #-9");                                         // the complement of SORT_FLAG_CASE
    emitter.instruction("and x9, x1, x9");                                      // the comparison family PHP selects on
    emitter.instruction("ands x10, x1, #8");                                    // isolate SORT_FLAG_CASE
    emitter.instruction("cset x10, ne");                                        // 1 when case folding was requested
    emitter.instruction(&format!("mov x11, #{}", super::KEY_COMPARATOR_REGULAR)); // default unknown flags to regular comparison
    emitter.instruction("cmp x9, #1");                                          // SORT_NUMERIC
    emitter.instruction(&format!("mov x12, #{}", super::KEY_COMPARATOR_NUMERIC)); // stage the numeric comparator selector
    emitter.instruction("csel x11, x12, x11, eq");                              // adopt the numeric selector
    emitter.instruction("cmp x9, #2");                                          // SORT_STRING
    emitter.instruction(&format!("mov x12, #{}", super::KEY_COMPARATOR_STRING)); // stage the string comparator selector
    emitter.instruction("add x12, x12, x10");                                   // case folding picks the adjacent selector
    emitter.instruction("csel x11, x12, x11, eq");                              // adopt the binary-string selector
    emitter.instruction("cmp x9, #5");                                          // SORT_LOCALE_STRING
    emitter.instruction(&format!("mov x12, #{}", super::KEY_COMPARATOR_LOCALE)); // stage the locale comparator selector
    emitter.instruction("csel x11, x12, x11, eq");                              // adopt the locale selector
    emitter.instruction("cmp x9, #6");                                          // SORT_NATURAL
    emitter.instruction(&format!("mov x12, #{}", super::KEY_COMPARATOR_NATURAL)); // stage the natural-order comparator selector
    emitter.instruction("add x12, x12, x10");                                   // case folding picks the adjacent selector
    emitter.instruction("csel x11, x12, x11, eq");                              // adopt the natural-order selector
    emitter.instruction(&format!(
        "orr x1, x2, x11, lsl #{}",
        super::KEY_COMPARATOR_SHIFT
    ));                                                                         // publish direction plus resolved comparator
    emitter.instruction("b __rt_hash_sort_links");                              // enter the shared relinking engine
}

/// Emits the bottom-up merge sort over a hash table's order links.
///
/// Key comparisons relink each entry as it is selected, with no allocation. A value comparison
/// or a user comparator can throw or read the table mid-pass, so those sorts record each pass's
/// order in the buffer their entry passes in the third argument, and publish the links only once
/// the pass is complete. The entry owns and frees that buffer.
///
/// Input `x0` is the table and `x1` is the mode. The 128-byte frame stores the table,
/// entries base, mode, run width, merge cursors and sizes, output head/tail, and merge
/// count. Entry indices use `-1` as the end-of-chain sentinel.
fn emit_sort_links(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_links ---");
    emitter.label_global("__rt_hash_sort_links");

    emitter.instruction("cbz x0, __rt_hsort_ret");                              // null tables have no links to reorder
    abi::emit_load_int_immediate(emitter, "x9", NULL_SENTINEL);
    emitter.instruction("cmp x0, x9");                                          // test the in-band null-container sentinel
    emitter.instruction("b.eq __rt_hsort_ret");                                 // sentinel-null tables have no header
    emitter.instruction("ldr x9, [x0]");                                        // load the live entry count
    emitter.instruction("cmp x9, #2");                                          // fewer than two entries are already ordered
    emitter.instruction("b.ge __rt_hsort_begin");                               // allocate a frame only when sorting is needed
    emitter.label("__rt_hsort_ret");
    emitter.instruction("ret");                                                 // return without mutating the table

    emitter.label("__rt_hsort_begin");
    // -- PHP's regular value order depends on its comparison schedule, not only on the pairs --
    emitter.instruction(&format!("cmp x1, #{}", super::MODE_VALUE_ASCENDING | super::MODE_STAGED)); // a plain asort()?
    emitter.instruction("b.eq __rt_hsort_zend_jump");                           // a conditional branch cannot leave the atom
    emitter.instruction(&format!("cmp x1, #{}", super::MODE_VALUE_DESCENDING | super::MODE_STAGED)); // a plain arsort()?
    emitter.instruction("b.eq __rt_hsort_zend_jump");                           // follow zend_sort's schedule
    for direction in [0, 1] {
        let mode = super::MODE_FLAGGED_VALUE | direction;
        emitter.instruction(&format!("cmp x1, #{mode}"));                       // a value sort under $flags?
        emitter.instruction("b.eq __rt_hsort_zend_jump");                       // follows the same schedule
    }
    emitter.instruction("tbnz x1, #2, __rt_hsort_zend_jump");                   // so does a user comparator
    emitter.instruction("b __rt_hsort_merge_entry");                            // every other mode merges
    emitter.label("__rt_hsort_zend_jump");
    emitter.instruction("b __rt_hash_sort_zend");                               // follow zend_sort's schedule
    emitter.label("__rt_hsort_merge_entry");
    emitter.instruction("sub sp, sp, #144");                                    // allocate the aligned merge-sort frame
    emitter.instruction("stp x29, x30, [sp, #128]");                            // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #128");                                   // establish the merge-sort frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the hash-table pointer
    hash_layout::emit_entries(emitter, "x9", "x0");
    emitter.instruction("str x9, [sp, #8]");                                    // save the entries-region base
    emitter.instruction("str x1, [sp, #16]");                                   // save direction and key/value mode bits
    emitter.instruction("mov x9, #1");                                          // seed the first pass with one-entry runs
    emitter.instruction("str x9, [sp, #24]");                                   // save the current run width
    emitter.instruction("str xzr, [sp, #96]");                                  // key sorts relink in place, with no order buffer
    emitter.instruction("tbz x1, #5, __rt_hsort_pass");                         // a key comparison neither throws nor reads the table
    emitter.instruction("str x2, [sp, #96]");                                   // the staged entry owns the order buffer and frees it on a throw

    emitter.label("__rt_hsort_pass");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the hash-table pointer
    emitter.instruction("ldr x10, [x9, #24]");                                  // start the pass at the current list head
    emitter.instruction("str x10, [sp, #32]");                                  // p = first left-run entry
    emitter.instruction("mov x10, #-1");                                        // initialize an empty output chain
    emitter.instruction("str x10, [sp, #64]");                                  // new head = none
    emitter.instruction("str x10, [sp, #72]");                                  // new tail = none
    emitter.instruction("str xzr, [sp, #80]");                                  // merge count = zero
    emitter.instruction("str xzr, [sp, #104]");                                 // this pass has not recorded an output entry yet

    emitter.label("__rt_hsort_run");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the left-run cursor
    emitter.instruction("cmn x9, #1");                                          // did the pass consume the entire source chain?
    emitter.instruction("b.eq __rt_hsort_pass_done");                           // publish the completed pass
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the merge count
    emitter.instruction("add x10, x10, #1");                                    // count this pair of runs
    emitter.instruction("str x10, [sp, #80]");                                  // retain the count for termination detection
    emitter.instruction("str x9, [sp, #40]");                                   // q starts at p before splitting the runs
    emitter.instruction("str xzr, [sp, #48]");                                  // left-run size starts at zero

    emitter.label("__rt_hsort_split");
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the discovered left-run size
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the current run width
    emitter.instruction("cmp x9, x10");                                         // has the left run reached the requested width?
    emitter.instruction("b.ge __rt_hsort_split_done");                          // q now starts the right run
    emitter.instruction("ldr x10, [sp, #40]");                                  // reload the split cursor
    emitter.instruction("cmn x10, #1");                                         // did the source chain end inside the left run?
    emitter.instruction("b.eq __rt_hsort_split_done");                          // keep the shorter final run
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x12, x11, x10, lsl #6");                           // address the split-cursor entry
    emitter.instruction("ldr x10, [x12, #56]");                                 // advance through the original next link
    emitter.instruction("str x10, [sp, #40]");                                  // q = next entry
    emitter.instruction("add x9, x9, #1");                                      // include the traversed entry in the left run
    emitter.instruction("str x9, [sp, #48]");                                   // persist the left-run size
    emitter.instruction("b __rt_hsort_split");                                  // continue locating the right run

    emitter.label("__rt_hsort_split_done");
    emitter.instruction("ldr x9, [sp, #24]");                                   // right runs are bounded by the same width
    emitter.instruction("str x9, [sp, #56]");                                   // save remaining right-run capacity

    emitter.label("__rt_hsort_plain_merge");
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload remaining left-run entries
    emitter.instruction("cbnz x9, __rt_hsort_have_left");                       // a nonempty left run needs comparison
    emitter.instruction("ldr x10, [sp, #56]");                                  // reload remaining right-run capacity
    emitter.instruction("cbz x10, __rt_hsort_run_done");                        // both runs are exhausted
    emitter.instruction("ldr x11, [sp, #40]");                                  // reload the right-run cursor
    emitter.instruction("cmn x11, #1");                                         // did the source chain end before the width bound?
    emitter.instruction("b.eq __rt_hsort_run_done");                            // no right entry remains to append
    emitter.instruction("b __rt_hsort_take_right");                             // only the right run has an entry

    emitter.label("__rt_hsort_have_left");
    emitter.instruction("ldr x10, [sp, #56]");                                  // reload remaining right-run capacity
    emitter.instruction("cbz x10, __rt_hsort_take_left");                       // an exhausted right run leaves the left entry
    emitter.instruction("ldr x11, [sp, #40]");                                  // reload the right-run cursor
    emitter.instruction("cmn x11, #1");                                         // is there a concrete right-run entry?
    emitter.instruction("b.eq __rt_hsort_take_left");                           // a short final right run leaves the left entry
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the left entry index
    emitter.instruction("add x0, x10, x9, lsl #6");                             // pass the left entry address
    emitter.instruction("add x1, x10, x11, lsl #6");                            // pass the right entry address
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the comparison mode
    emitter.instruction("bl __rt_hash_sort_compare_guarded");                   // compare the two run heads
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the direction bit after the call
    emitter.instruction("tbnz x9, #0, __rt_hsort_choose_desc");                 // descending reverses the choice
    emitter.instruction("cmp x0, #0");                                          // compare left against right for ascending order
    emitter.instruction("b.le __rt_hsort_take_left");                           // take left on equality to preserve stability
    emitter.instruction("b __rt_hsort_take_right");                             // the right operand sorts first
    emitter.label("__rt_hsort_choose_desc");
    emitter.instruction("cmp x0, #0");                                          // compare left against right for descending order
    emitter.instruction("b.ge __rt_hsort_take_left");                           // take left on equality to preserve stability

    emitter.label("__rt_hsort_take_right");
    emitter.instruction("ldr x9, [sp, #40]");                                   // select the current right-run entry
    emitter.instruction("str x9, [sp, #88]");                                   // save the selected entry index
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x11, x10, x9, lsl #6");                            // address the selected entry
    emitter.instruction("ldr x12, [x11, #56]");                                 // read its original successor before relinking
    emitter.instruction("str x12, [sp, #40]");                                  // advance the right-run cursor
    emitter.instruction("ldr x9, [sp, #56]");                                   // reload remaining right-run capacity
    emitter.instruction("sub x9, x9, #1");                                      // consume one right-run entry
    emitter.instruction("str x9, [sp, #56]");                                   // persist the remaining capacity
    emitter.instruction("b __rt_hsort_append");                                 // append the selected entry

    emitter.label("__rt_hsort_take_left");
    emitter.instruction("ldr x9, [sp, #32]");                                   // select the current left-run entry
    emitter.instruction("str x9, [sp, #88]");                                   // save the selected entry index
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x11, x10, x9, lsl #6");                            // address the selected entry
    emitter.instruction("ldr x12, [x11, #56]");                                 // read its original successor before relinking
    emitter.instruction("str x12, [sp, #32]");                                  // advance the left-run cursor
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload remaining left-run entries
    emitter.instruction("sub x9, x9, #1");                                      // consume one left-run entry
    emitter.instruction("str x9, [sp, #48]");                                   // persist the remaining size

    emitter.label("__rt_hsort_append");
    emitter.instruction("ldr x9, [sp, #88]");                                   // reload the selected entry index
    emitter.instruction("ldr x10, [sp, #96]");                                  // reload the private order buffer, if any
    emitter.instruction("cbnz x10, __rt_hsort_append_staged");                  // a user comparator records the order first
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x11, x10, x9, lsl #6");                            // address the selected entry
    emitter.instruction("ldr x12, [sp, #72]");                                  // reload the output tail index
    emitter.instruction("str x12, [x11, #48]");                                 // selected entry prev = old output tail
    emitter.instruction("cmn x12, #1");                                         // is this the first output entry of the pass?
    emitter.instruction("b.eq __rt_hsort_first");                               // publish it as the output head
    emitter.instruction("add x13, x10, x12, lsl #6");                           // address the previous output tail
    emitter.instruction("str x9, [x13, #56]");                                  // previous tail next = selected entry
    emitter.instruction("b __rt_hsort_tail");                                   // retain the existing output head
    emitter.label("__rt_hsort_first");
    emitter.instruction("str x9, [sp, #64]");                                   // output head = first selected entry
    emitter.label("__rt_hsort_tail");
    emitter.instruction("str x9, [sp, #72]");                                   // output tail = selected entry
    emitter.instruction("b __rt_hsort_plain_merge");                            // merge the remaining run entries
    emitter.label("__rt_hsort_append_staged");
    emitter.instruction("ldr x11, [sp, #104]");                                 // reload how many entries this pass has recorded
    emitter.instruction("str x9, [x10, x11, lsl #3]");                          // record the selected slot without touching its links
    emitter.instruction("add x11, x11, #1");                                    // count the recorded entry
    emitter.instruction("str x11, [sp, #104]");                                 // persist the recorded count
    emitter.instruction("b __rt_hsort_plain_merge");                            // merge the remaining run entries

    emitter.label("__rt_hsort_run_done");
    emitter.instruction("ldr x9, [sp, #40]");                                   // q now points to the following run pair
    emitter.instruction("str x9, [sp, #32]");                                   // p = q for the next merge
    emitter.instruction("b __rt_hsort_run");                                    // process the next pair of runs

    emitter.label("__rt_hsort_pass_done");
    emitter.instruction("ldr x10, [sp, #96]");                                  // reload the private order buffer, if any
    emitter.instruction("cbnz x10, __rt_hsort_relink_staged");                  // a user comparator publishes the recorded order now
    emitter.instruction("ldr x9, [sp, #72]");                                   // reload the completed output tail
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x11, x10, x9, lsl #6");                            // address the completed output tail
    emitter.instruction("mov x12, #-1");                                        // materialize the end-of-chain sentinel
    emitter.instruction("str x12, [x11, #56]");                                 // terminate the rebuilt forward chain
    emitter.instruction("b __rt_hsort_relink_done");                            // the in-place pass already linked every entry
    emitter.label("__rt_hsort_relink_staged");
    emitter.instruction("mov x9, #0");                                          // start relinking at the first recorded entry
    emitter.label("__rt_hsort_relink");
    emitter.instruction("ldr x10, [sp, #104]");                                 // reload how many entries this pass recorded
    emitter.instruction("cmp x9, x10");                                         // have all recorded entries been linked?
    emitter.instruction("b.ge __rt_hsort_relink_done");                         // publish the completed chain
    emitter.instruction("ldr x11, [sp, #96]");                                  // reload the private order buffer
    emitter.instruction("ldr x12, [x11, x9, lsl #3]");                          // load this position's slot index
    emitter.instruction("ldr x13, [sp, #8]");                                   // reload the entries-region base
    emitter.instruction("add x14, x13, x12, lsl #6");                           // address the entry
    emitter.instruction("cbz x9, __rt_hsort_relink_head");                      // the first entry has no predecessor
    emitter.instruction("sub x15, x9, #1");                                     // the predecessor occupies the previous slot
    emitter.instruction("ldr x15, [x11, x15, lsl #3]");                         // load the predecessor slot index
    emitter.instruction("b __rt_hsort_relink_prev");                            // store that predecessor
    emitter.label("__rt_hsort_relink_head");
    emitter.instruction("mov x15, #-1");                                        // the head's prev link is the end sentinel
    emitter.instruction("str x12, [sp, #64]");                                  // remember the pass head
    emitter.label("__rt_hsort_relink_prev");
    emitter.instruction("str x15, [x14, #48]");                                 // publish the prev link
    emitter.instruction("add x15, x9, #1");                                     // the successor occupies the next slot
    emitter.instruction("cmp x15, x10");                                        // is this the final recorded entry?
    emitter.instruction("b.eq __rt_hsort_relink_tail");                         // store the tail sentinel
    emitter.instruction("ldr x15, [x11, x15, lsl #3]");                         // load the successor slot index
    emitter.instruction("b __rt_hsort_relink_next");                            // store that successor
    emitter.label("__rt_hsort_relink_tail");
    emitter.instruction("mov x15, #-1");                                        // the tail's next link is the end sentinel
    emitter.instruction("str x12, [sp, #72]");                                  // remember the pass tail
    emitter.label("__rt_hsort_relink_next");
    emitter.instruction("str x15, [x14, #56]");                                 // publish the next link
    emitter.instruction("add x9, x9, #1");                                      // advance to the next recorded entry
    emitter.instruction("b __rt_hsort_relink");                                 // continue relinking the finished pass
    emitter.label("__rt_hsort_relink_done");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the hash-table pointer
    emitter.instruction("ldr x10, [sp, #64]");                                  // reload the completed output head
    emitter.instruction("str x10, [x9, #24]");                                  // publish the pass head in the table header
    emitter.instruction("ldr x10, [sp, #72]");                                  // reload the completed output tail
    emitter.instruction("str x10, [x9, #32]");                                  // publish the pass tail in the table header
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the number of merged run pairs
    emitter.instruction("cmp x10, #1");                                         // one run means the list is fully sorted
    emitter.instruction("b.le __rt_hsort_finish");                              // finish after the converged pass
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the current run width
    emitter.instruction("lsl x10, x10, #1");                                    // double the run width for the next pass
    emitter.instruction("str x10, [sp, #24]");                                  // persist the wider run size
    emitter.instruction("b __rt_hsort_pass");                                   // merge adjacent wider runs

    emitter.label("__rt_hsort_finish");
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #144");                                    // release the merge-sort frame
    emitter.instruction("ret");                                                 // return with the table reordered in place
}

/// Emits the comparator that reads two entry operands and applies the selected PHP rule.
///
/// Input `x0`/`x1` are the left/right entry addresses and `x2` the mode. The user paths call the
/// comparator in `x19` with the capture environment in `x20`. The boxed-key path (mode bit 4)
/// also requires `x21` to hold the entry's two in-flight box slots, as its sort entry sets it.
fn emit_compare_entries(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_compare_entries ---");
    emitter.label_global("__rt_hash_sort_compare_entries");
    // -- set up the frame and keep both entries --
    emitter.instruction("sub sp, sp, #96");                                     // allocate an aligned comparison frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the comparison frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save the right entry address
    emitter.instruction("str x0, [sp, #64]");                                   // save the left entry address
    emitter.instruction("str x2, [sp, #8]");                                    // save the comparison mode
    emitter.instruction("tbnz x2, #2, __rt_hsort_cmp_user");                    // user sorts call the comparator instead of PHP's table
    emitter.instruction("mov x1, x2");                                          // pass the mode to the left operand reader
    emitter.instruction("bl __rt_hash_sort_triple");                            // materialize the left comparison triple
    emitter.instruction("str x0, [sp, #16]");                                   // save the left runtime tag
    emitter.instruction("str x1, [sp, #24]");                                   // save the left low payload word
    emitter.instruction("str x2, [sp, #32]");                                   // save the left high payload word
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the right entry address
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the comparison mode
    emitter.instruction("bl __rt_hash_sort_triple");                            // materialize the right comparison triple
    emitter.instruction("str x0, [sp, #40]");                                   // save the right runtime tag
    emitter.instruction("str x1, [sp, #48]");                                   // save the right low payload word
    emitter.instruction("str x2, [sp, #56]");                                   // save the right high payload word
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the key/value mode bit
    emitter.instruction("tbnz x9, #1, __rt_hsort_cmp_value");                   // value sorts use PHP comparison
    emitter.instruction("ldr x0, [sp, #24]");                                   // pass the left normalized key payload
    emitter.instruction("ldr x1, [sp, #32]");                                   // pass the left key length or integer sentinel
    emitter.instruction("ldr x2, [sp, #48]");                                   // pass the right normalized key payload
    emitter.instruction("ldr x3, [sp, #56]");                                   // pass the right key length or integer sentinel
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the mode word for its comparator selector
    emitter.instruction(&format!(
        "lsr x4, x9, #{}",
        super::KEY_COMPARATOR_SHIFT
    ));                                                                         // nothing rides above the selector, so a shift isolates it
    emitter.instruction("cbz x4, __rt_hsort_cmp_key_regular");                  // an omitted or SORT_REGULAR flag keeps the original comparator
    emitter.instruction("bl __rt_key_compare_flagged");                         // apply the ordering PHP's $flags selected
    emitter.instruction("b __rt_hsort_cmp_done");                               // skip the general value comparator
    emitter.label("__rt_hsort_cmp_key_regular");
    emitter.instruction("bl __rt_key_compare_regular");                         // apply exact SORT_REGULAR key ordering
    emitter.instruction("b __rt_hsort_cmp_done");                               // skip the general value comparator
    emitter.label("__rt_hsort_cmp_value");
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the mode word
    emitter.instruction("tbnz x9, #3, __rt_hsort_cmp_nat");                     // bit 3 compares integer decimals, not numeric magnitude
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the left runtime tag
    emitter.instruction("ldr x1, [sp, #24]");                                   // pass the left low payload word
    emitter.instruction("ldr x2, [sp, #32]");                                   // pass the left high payload word
    emitter.instruction("ldr x3, [sp, #40]");                                   // pass the right runtime tag
    emitter.instruction("ldr x4, [sp, #48]");                                   // pass the right low payload word
    emitter.instruction("ldr x5, [sp, #56]");                                   // pass the right high payload word
    // -- a value in a PHP reference cell can be rewritten by __toString(), so pass the cell --
    emitter.instruction("ldr x9, [sp, #64]");                                   // reload the left entry
    emitter.instruction("ldr x10, [x9, #40]");                                  // read its value tag
    emitter.instruction("ldr x11, [x9, #24]");                                  // read its reference cell, when it has one
    emitter.instruction("cmp x10, #11");                                        // does the left entry belong to a reference set?
    emitter.instruction("csel x6, x11, xzr, eq");                               // pass that cell, or no storage
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the right entry
    emitter.instruction("ldr x10, [x9, #40]");                                  // read its value tag
    emitter.instruction("ldr x11, [x9, #24]");                                  // read its reference cell, when it has one
    emitter.instruction("cmp x10, #11");                                        // does the right entry belong to a reference set?
    emitter.instruction("csel x7, x11, xzr, eq");                               // pass that cell, or no storage
    emitter.instruction("bl __rt_php_sort_compare_refs");                       // apply PHP's sorting order
    emitter.instruction("b __rt_hsort_cmp_done");                               // value comparison is complete
    emitter.label("__rt_hsort_cmp_nat");
    emitter.instruction("ldr x9, [sp, #24]");                                   // load the left integer value
    emitter.instruction("ldr x10, [sp, #48]");                                  // load the right integer value
    emitter.instruction("tbnz x9, #63, __rt_hsort_nat_left_neg");               // a negative decimal sorts before a non-negative one
    emitter.instruction("tbnz x10, #63, __rt_hsort_nat_gt");                    // the right value is the only negative
    emitter.instruction("cmp x9, x10");                                         // both are non-negative, so numeric order matches
    emitter.instruction("b.lt __rt_hsort_nat_lt");                              // the smaller magnitude comes first
    emitter.instruction("b.gt __rt_hsort_nat_gt");                              // the larger magnitude comes later
    emitter.instruction("b __rt_hsort_nat_eq");                                 // equal values compare equal
    emitter.label("__rt_hsort_nat_left_neg");
    emitter.instruction("tbz x10, #63, __rt_hsort_nat_lt");                     // only the left value is negative
    emitter.instruction("cmp x9, x10");                                         // both are negative, so the smaller magnitude comes first
    emitter.instruction("b.lt __rt_hsort_nat_gt");                              // the more negative value has the larger magnitude
    emitter.instruction("b.gt __rt_hsort_nat_lt");                              // the less negative value comes first
    emitter.label("__rt_hsort_nat_eq");
    emitter.instruction("mov x0, #0");                                          // equal integers compare equal
    emitter.instruction("b __rt_hsort_cmp_done");                               // return that result
    emitter.label("__rt_hsort_nat_lt");
    emitter.instruction("mov x0, #-1");                                         // the left decimal spelling sorts first
    emitter.instruction("b __rt_hsort_cmp_done");                               // return that result
    emitter.label("__rt_hsort_nat_gt");
    emitter.instruction("mov x0, #1");                                          // the right decimal spelling sorts first
    emitter.instruction("b __rt_hsort_cmp_done");                               // return that result
    emitter.label("__rt_hsort_cmp_user");
    emitter.instruction("tbnz x2, #4, __rt_hsort_cmp_user_boxed");              // bit 4 hands the comparator boxed operands
    emitter.instruction("tbnz x2, #1, __rt_hsort_cmp_user_value");              // bit 1 selects entry values; otherwise the comparator sees keys
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the left integer key
    emitter.instruction("ldr x1, [x1, #8]");                                    // load the right integer key
    emitter.instruction("b __rt_hsort_cmp_user_call");                          // call the comparator with the two keys
    emitter.label("__rt_hsort_cmp_user_value");
    emitter.instruction("ldr x9, [x0, #24]");                                   // load the left value payload word
    emitter.instruction("ldr x1, [x1, #24]");                                   // load the right value payload word
    emitter.label("__rt_hsort_cmp_user_call");
    emitter.instruction("mov x0, x9");                                          // pass the left operand in the first argument register
    emitter.instruction("cbz x20, __rt_hsort_cmp_user_go");                     // keep the two-argument ABI when the comparator captures nothing
    emitter.instruction("mov x2, x20");                                         // pass the capture environment after the compared pair
    emitter.label("__rt_hsort_cmp_user_go");
    emitter.instruction("blr x19");                                             // call the user comparator; its signed result is the order
    emitter.instruction("b __rt_hsort_cmp_done");                               // restore the comparison frame and return that result
    emitter.label("__rt_hsort_cmp_user_boxed");
    emitter.instruction("tbnz x2, #6, __rt_hsort_cmp_user_refs");               // a $flags comparator reads its operands by reference
    emit_box_entry_operand_aarch64(emitter, "left");
    emitter.instruction("str x0, [sp, #24]");                                   // save the boxed left key
    emitter.instruction("str x0, [x21]");                                       // record the left box in the sort entry's frame
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the right entry address
    emit_box_entry_operand_aarch64(emitter, "right");
    emitter.instruction("str x0, [sp, #32]");                                   // save the boxed right key
    emitter.instruction("str x0, [x21, #8]");                                   // record the right box in the sort entry's frame
    emitter.instruction("mov x1, x0");                                          // pass the boxed right key as the second argument
    emitter.instruction("ldr x0, [sp, #24]");                                   // pass the boxed left key as the first argument
    emitter.instruction("cbz x20, __rt_hsort_cmp_user_boxed_go");               // keep the two-argument ABI when the comparator captures nothing
    emitter.instruction("mov x2, x20");                                         // pass the capture environment after the compared pair
    emitter.label("__rt_hsort_cmp_user_boxed_go");
    emitter.instruction("blr x19");                                             // call the user comparator with the borrowed boxes
    emitter.label("__rt_hsort_cmp_user_boxed_return");
    emitter.instruction("str x0, [sp, #40]");                                   // save the signed order across the releases
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the boxed left key
    emitter.instruction("bl __rt_decref_mixed");                                // release the left box
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the boxed right key
    emitter.instruction("bl __rt_decref_mixed");                                // release the right box
    emitter.instruction("stp xzr, xzr, [x21]");                                 // no key box is in flight any more
    emitter.instruction("ldr x0, [sp, #40]");                                   // return the comparator's signed order
    emitter.instruction("b __rt_hsort_cmp_done");                               // restore the comparison frame
    emit_reference_operands_aarch64(emitter);
    emitter.label("__rt_hsort_cmp_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the comparison frame
    emitter.instruction("ret");                                                 // return the signed comparison result in x0
}

/// Calls a `$flags` comparator with the address of each operand's storage.
///
/// A reference entry passes its cell, so the comparator reads what a `__toString()` left there;
/// any other entry passes its in-flight box slot.
fn emit_reference_operands_aarch64(emitter: &mut Emitter) {
    emitter.label("__rt_hsort_cmp_user_refs");
    // -- release the boxes a thrown comparison of this pair left behind --
    for box_offset in [0, 8] {
        emitter.instruction(&format!("ldr x0, [x21, #{box_offset}]"));          // take the stale box, if any
        emitter.instruction(&format!("str xzr, [x21, #{box_offset}]"));         // forget it before releasing it
        emitter.instruction("bl __rt_decref_mixed");                            // a null slot is ignored
    }
    for (side, entry, slot, box_offset) in [("left", 64, 24, 0), ("right", 0, 32, 8)] {
        let boxed = format!("__rt_hsort_ref_{side}_boxed");
        let ready = format!("__rt_hsort_ref_{side}_ready");
        // -- pick this operand's storage --
        emitter.instruction(&format!("ldr x0, [sp, #{entry}]"));                // reload the entry address
        emitter.instruction("ldr x9, [x0, #40]");                               // read its value tag
        emitter.instruction("cmp x9, #11");                                     // does it belong to a reference set?
        emitter.instruction(&format!("b.ne {boxed}"));                          // a plain value is boxed
        emitter.instruction("ldr x9, [x0, #24]");                               // pass the reference cell itself
        emitter.instruction(&format!("str xzr, [sp, #{slot}]"));                // there is no box to release
        emitter.instruction(&format!("b {ready}"));                             // keep that address
        emitter.label(&boxed);
        emit_box_entry_operand_aarch64(emitter, &format!("ref_{side}"));
        emitter.instruction(&format!("str x0, [sp, #{slot}]"));                 // save the box to release
        emitter.instruction(&format!("str x0, [x21, #{box_offset}]"));          // record it for a throwing comparison
        emitter.instruction(&format!("add x9, x21, #{box_offset}"));            // pass the slot holding it
        emitter.label(&ready);
        if side == "left" {
            emitter.instruction("str x9, [sp, #40]");                           // keep the left operand's address
        }
    }
    emitter.instruction("mov x1, x9");                                          // pass the right operand's address
    emitter.instruction("ldr x0, [sp, #40]");                                   // pass the left operand's address
    emitter.instruction("mov x2, x20");                                         // pass PHP's $flags word
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_compare_skip_to_string", 0);
    emitter.instruction("cbz x9, __rt_hsort_cmp_user_refs_go");                 // an ordinary comparison keeps PHP's flags
    emitter.instruction("orr x2, x2, #256");                                    // the comparator then converts no object
    emitter.label("__rt_hsort_cmp_user_refs_go");
    emitter.instruction("blr x19");                                             // call the comparator
    emitter.instruction("b __rt_hsort_cmp_user_boxed_return");                  // release the boxes and return its order
}

/// Boxes the operand of the entry at `x0` into a new Mixed cell returned in `x0`.
///
/// Mode bit 1, saved at `[sp, #8]`, selects the entry's value instead of its key. `side` keeps
/// the labels of the two call sites apart.
fn emit_box_entry_operand_aarch64(emitter: &mut Emitter, side: &str) {
    let key = format!("__rt_hsort_box_key_{side}");
    let done = format!("__rt_hsort_box_done_{side}");
    // -- box the entry's key or value as a comparator operand --
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the mode word
    emitter.instruction(&format!("tbz x1, #1, {key}"));                         // a key sort boxes the entry key
    emitter.instruction("bl __rt_hash_sort_triple");                            // read the entry value as a tagged triple
    emitter.instruction("bl __rt_mixed_from_value");                            // box the value into an owned Mixed cell
    emitter.instruction(&format!("b {done}"));                                  // the value box is ready
    emitter.label(&key);
    emit_box_entry_key_aarch64(emitter);
    emitter.label(&done);
}

/// Boxes the key of the hash entry at `x0` into a new Mixed cell returned in `x0`.
///
/// An integer key (high word `-1`) boxes with tag 0; any other key is a string whose low word
/// is its pointer and high word its length, boxed with tag 1 (copied into the cell).
fn emit_box_entry_key_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x1, [x0, #8]");                                    // load the key's low word (integer or string pointer)
    emitter.instruction("ldr x2, [x0, #16]");                                   // load the key length or the integer-key sentinel
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string key
    emitter.instruction("cmn x2, #1");                                          // is this the integer-key sentinel?
    emitter.instruction("csel x0, xzr, x0, eq");                                // runtime tag 0 = integer key
    emitter.instruction("bl __rt_mixed_from_value");                            // box the key into an owned Mixed cell
}

/// Emits the operand reader that maps an entry key or value to a PHP comparison triple.
fn emit_sort_triple(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_triple ---");
    emitter.label_global("__rt_hash_sort_triple");
    emitter.instruction("tbnz x1, #1, __rt_hsort_triple_value");                // select entry value for value sorts
    emitter.instruction("ldr x2, [x0, #16]");                                   // load key length or integer-key sentinel
    emitter.instruction("ldr x1, [x0, #8]");                                    // load key pointer or integer payload
    emitter.instruction("cmn x2, #1");                                          // test for a normalized integer key
    emitter.instruction("b.ne __rt_hsort_triple_key_str");                      // string keys retain pointer and length
    emitter.instruction("mov x0, #0");                                          // runtime tag zero denotes an integer
    emitter.instruction("mov x2, #-1");                                         // retain the integer-key sentinel
    emitter.instruction("ret");                                                 // return the integer key triple
    emitter.label("__rt_hsort_triple_key_str");
    emitter.instruction("mov x0, #1");                                          // runtime tag one denotes a string
    emitter.instruction("ret");                                                 // return the borrowed string key triple
    emitter.label("__rt_hsort_triple_value");
    emitter.instruction("ldr x3, [x0, #40]");                                   // load the per-entry value tag
    emitter.instruction("ldr x1, [x0, #24]");                                   // load the low value payload word
    emitter.instruction("ldr x2, [x0, #32]");                                   // load the high value payload word
    emitter.instruction("cmp x3, #11");                                         // does this entry belong to a PHP reference set?
    emitter.instruction("b.ne __rt_hsort_triple_value_tagged");                 // ordinary entries already carry a value payload
    emitter.instruction("ldr x1, [x1]");                                        // sort the value the reference cell owns, not the cell
    emitter.instruction("b __rt_hsort_triple_value_boxed");                     // the referenced payload is always a boxed Mixed value
    emitter.label("__rt_hsort_triple_value_tagged");
    emitter.instruction("cmp x3, #7");                                          // test whether the entry holds a boxed Mixed cell
    emitter.instruction("b.eq __rt_hsort_triple_value_boxed");                  // boxed values need unboxing
    emitter.instruction("mov x0, x3");                                          // publish the concrete runtime tag
    emitter.instruction("ret");                                                 // return the borrowed unboxed value triple
    emitter.label("__rt_hsort_triple_value_boxed");
    emitter.instruction("mov x0, x1");                                          // pass the borrowed Mixed cell to the unboxer
    emitter.instruction("b __rt_mixed_unbox");                                  // tail-branch so the peeled triple returns directly
}

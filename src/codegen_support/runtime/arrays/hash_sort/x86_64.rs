//! Purpose:
//! Emits the x86_64 System V stable linked-list merge sort for hash-backed PHP arrays.
//!
//! Called from:
//! - `super::emit_hash_sort()` when the compilation target is x86_64.
//!
//! Key details:
//! - The target implementation mirrors AArch64's bottom-up merge passes and comparison
//!   contract while respecting the System V register ABI.
//! - Equal operands are taken from the left run, so relinking preserves PHP 8 stability.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::sentinels::NULL_SENTINEL;

/// Emits the x86_64 entry stubs, merge-sort engine, comparator, and operand reader.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_entry_points(emitter);
    emit_sort_links(emitter);
    emit_compare_entries(emitter);
    emit_sort_triple(emitter);
}

/// Emits the four entry stubs that select a mode and tail-jump into the shared engine.
///
/// A value sort knows its whole mode word at emit time. A key sort carries PHP's `$flags` in
/// `rsi`, so its stub only picks the direction and lets the shared resolver fold the flag word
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
        emitter.instruction(&format!("mov edx, {}", mode));                     // select the key-sort direction
        emitter.instruction("jmp __rt_hash_key_sort_enter");                    // resolve PHP sort flags into the mode word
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
    emitter.instruction(&format!("mov esi, {}", super::MODE_VALUE_ASCENDING | 8)); // value sort using decimal natural order
    emitter.instruction("jmp __rt_hash_sort_links");                            // enter the shared relinking engine
    emit_key_sort_entry(emitter);
}

/// Emits the shared key-sort prologue that resolves PHP's `$flags` into a comparator selector.
///
/// PHP picks the comparator from `$flags & ~SORT_FLAG_CASE`, and every value outside the four
/// it recognizes, including `3`, `4` and `999`, falls back to `SORT_REGULAR` rather than
/// raising. The resolution happens once per call rather than once per comparison, and it uses
/// only scratch registers so the stub stays a tail jump with no frame of its own.
fn emit_key_sort_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_key_sort_enter (resolve PHP sort flags) ---");
    emitter.label_global("__rt_hash_key_sort_enter");
    emitter.instruction("mov r10, rsi");                                        // copy the raw PHP flag word
    emitter.instruction("and r10, -9");                                         // drop SORT_FLAG_CASE
    emitter.instruction("mov r11, rsi");                                        // copy the raw flag word again
    emitter.instruction("and r11, 8");                                          // isolate SORT_FLAG_CASE
    emitter.instruction("shr r11, 3");                                          // 1 when case folding was requested
    emitter.instruction(&format!("mov esi, {}", super::KEY_COMPARATOR_REGULAR)); // default to SORT_REGULAR
    emitter.instruction(&format!("mov eax, {}", super::KEY_COMPARATOR_NUMERIC)); // stage the numeric comparator selector
    emitter.instruction("cmp r10, 1");                                          // SORT_NUMERIC
    emitter.instruction("cmove rsi, rax");                                      // adopt the numeric selector
    emitter.instruction(&format!("mov eax, {}", super::KEY_COMPARATOR_STRING)); // stage the string comparator selector
    emitter.instruction("add rax, r11");                                        // case folding picks the adjacent selector
    emitter.instruction("cmp r10, 2");                                          // SORT_STRING
    emitter.instruction("cmove rsi, rax");                                      // adopt the binary-string selector
    emitter.instruction(&format!("mov eax, {}", super::KEY_COMPARATOR_LOCALE)); // stage the locale comparator selector
    emitter.instruction("cmp r10, 5");                                          // SORT_LOCALE_STRING
    emitter.instruction("cmove rsi, rax");                                      // adopt the locale selector
    emitter.instruction(&format!("mov eax, {}", super::KEY_COMPARATOR_NATURAL)); // stage the natural-order comparator selector
    emitter.instruction("add rax, r11");                                        // case folding picks the adjacent selector
    emitter.instruction("cmp r10, 6");                                          // SORT_NATURAL
    emitter.instruction("cmove rsi, rax");                                      // adopt the natural-order selector
    emitter.instruction(&format!("shl rsi, {}", super::KEY_COMPARATOR_SHIFT));  // park the selector clear of the mode bits
    emitter.instruction("or rsi, rdx");                                         // publish direction plus resolved comparator
    emitter.instruction("jmp __rt_hash_sort_links");                            // enter the shared relinking engine
}

/// Emits the bottom-up merge sort over a hash table's order links.
///
/// Key comparisons relink each entry as it is selected, with no allocation. A value comparison
/// or a user comparator can throw or read the table mid-pass, so those sorts record each pass's
/// order in the buffer their entry passes in the third argument, and publish the links only once
/// the pass is complete. The entry owns and frees that buffer.
///
/// Input `rdi` is the table and `rsi` is the mode. A user comparator's entry also passes its
/// order buffer in `rdx` and, for a mixed-key `uksort()`, the address of its two in-flight box
/// slots in `rcx`; other modes leave `rcx` unspecified and never read it. The frame stores the
/// table, entries base, mode, run width, merge cursors and sizes, output head/tail, merge count,
/// order buffer (`rbp - 104`), and box-slot address (`rbp - 120`, passed on to every comparison).
fn emit_sort_links(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_links ---");
    emitter.label_global("__rt_hash_sort_links");

    emitter.instruction("test rdi, rdi");                                       // null tables have no links to reorder
    emitter.instruction("jz __rt_hsort_ret");                                   // return before dereferencing a null table
    abi::emit_load_int_immediate(emitter, "r10", NULL_SENTINEL);
    emitter.instruction("cmp rdi, r10");                                        // test the in-band null-container sentinel
    emitter.instruction("je __rt_hsort_ret");                                   // sentinel-null tables have no header
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the live entry count
    emitter.instruction("cmp r10, 2");                                          // fewer than two entries are already ordered
    emitter.instruction("jge __rt_hsort_begin");                                // allocate a frame only when sorting is needed
    emitter.label("__rt_hsort_ret");
    emitter.instruction("ret");                                                 // return without mutating the table

    emitter.label("__rt_hsort_begin");
    // -- PHP's regular value order depends on its comparison schedule, not only on the pairs --
    emitter.instruction(&format!("cmp rsi, {}", super::MODE_VALUE_ASCENDING | super::MODE_STAGED)); // a plain asort()?
    emitter.instruction("je __rt_hash_sort_zend");                              // follow zend_sort's schedule
    emitter.instruction(&format!("cmp rsi, {}", super::MODE_VALUE_DESCENDING | super::MODE_STAGED)); // a plain arsort()?
    emitter.instruction("je __rt_hash_sort_zend");                              // follow zend_sort's schedule
    for direction in [0, 1] {
        let mode = super::MODE_FLAGGED_VALUE | direction;
        emitter.instruction(&format!("cmp rsi, {mode}"));                       // a value sort under $flags?
        emitter.instruction("je __rt_hash_sort_zend");                          // follows the same schedule
    }
    emitter.instruction(&format!("test rsi, {}", super::MODE_USER_KEY));        // is there a user comparator?
    emitter.instruction("jnz __rt_hash_sort_zend");                             // it follows zend_sort's schedule too
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the merge-sort frame pointer
    emitter.instruction("sub rsp, 128");                                        // allocate the aligned merge-sort frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the hash-table pointer
    emitter.instruction("mov QWORD PTR [rbp - 120], rcx");                      // save a mixed-key uksort's in-flight box slots (other modes ignore it)
    hash_layout::emit_entries(emitter, "r10", "rdi");
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the entries-region base
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save direction and key/value mode bits
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // seed the first pass with one-entry runs
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");                        // key sorts relink in place, with no order buffer
    emitter.instruction(&format!("test rsi, {}", super::MODE_STAGED));          // does this sort stage its passes?
    emitter.instruction("jz __rt_hsort_pass");                                  // a key comparison neither throws nor reads the table
    emitter.instruction("mov QWORD PTR [rbp - 104], rdx");                      // the staged entry owns the order buffer and frees it on a throw

    emitter.label("__rt_hsort_pass");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer
    emitter.instruction("mov r11, QWORD PTR [r10 + 24]");                       // start the pass at the current list head
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // p = first left-run entry
    emitter.instruction("mov QWORD PTR [rbp - 72], -1");                        // new head = none
    emitter.instruction("mov QWORD PTR [rbp - 80], -1");                        // new tail = none
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // merge count = zero
    emitter.instruction("mov QWORD PTR [rbp - 112], 0");                        // this pass has not recorded an output entry yet

    emitter.label("__rt_hsort_run");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the left-run cursor
    emitter.instruction("cmp r10, -1");                                         // did the pass consume the entire source chain?
    emitter.instruction("je __rt_hsort_pass_done");                             // publish the completed pass
    emitter.instruction("add QWORD PTR [rbp - 88], 1");                         // count this pair of runs
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // q starts at p before splitting the runs
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // left-run size starts at zero

    emitter.label("__rt_hsort_split");
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the discovered left-run size
    emitter.instruction("cmp r10, QWORD PTR [rbp - 32]");                       // has the left run reached the width?
    emitter.instruction("jge __rt_hsort_split_done");                           // q now starts the right run
    emitter.instruction("mov r11, QWORD PTR [rbp - 48]");                       // reload the split cursor
    emitter.instruction("cmp r11, -1");                                         // did the source chain end inside the left run?
    emitter.instruction("je __rt_hsort_split_done");                            // keep the shorter final run
    emitter.instruction("mov rax, r11");                                        // copy the slot index before scaling
    emitter.instruction("shl rax, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add rax, QWORD PTR [rbp - 16]");                       // address the split-cursor entry
    emitter.instruction("mov r11, QWORD PTR [rax + 56]");                       // advance through the original next link
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // q = next entry
    emitter.instruction("add QWORD PTR [rbp - 56], 1");                         // include the traversed entry in the left run
    emitter.instruction("jmp __rt_hsort_split");                                // continue locating the right run

    emitter.label("__rt_hsort_split_done");
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // right runs use the same width bound
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // save remaining right-run capacity

    emitter.label("__rt_hsort_merge");
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // does the left run still contain entries?
    emitter.instruction("jne __rt_hsort_have_left");                            // a nonempty left run needs comparison
    emitter.instruction("cmp QWORD PTR [rbp - 64], 0");                         // does right-run capacity remain?
    emitter.instruction("je __rt_hsort_run_done");                              // both runs are exhausted
    emitter.instruction("cmp QWORD PTR [rbp - 48], -1");                        // is there a concrete right entry?
    emitter.instruction("je __rt_hsort_run_done");                              // the source chain ended early
    emitter.instruction("jmp __rt_hsort_take_right");                           // only the right run has an entry

    emitter.label("__rt_hsort_have_left");
    emitter.instruction("cmp QWORD PTR [rbp - 64], 0");                         // does right-run capacity remain?
    emitter.instruction("je __rt_hsort_take_left");                             // an exhausted right run leaves the left entry
    emitter.instruction("cmp QWORD PTR [rbp - 48], -1");                        // is there a concrete right entry?
    emitter.instruction("je __rt_hsort_take_left");                             // a short final right run leaves the left entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // load the left entry index
    emitter.instruction("shl rdi, 6");                                          // convert the left index to an entry offset
    emitter.instruction("add rdi, QWORD PTR [rbp - 16]");                       // pass the left entry address
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // load the right entry index
    emitter.instruction("shl rsi, 6");                                          // convert the right index to an entry offset
    emitter.instruction("add rsi, QWORD PTR [rbp - 16]");                       // pass the right entry address
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the comparison mode
    emitter.instruction("mov rcx, QWORD PTR [rbp - 120]");                      // pass the in-flight box slots on to the comparison
    emitter.instruction("call __rt_hash_sort_compare_guarded");                 // compare the two run heads
    emitter.instruction("test QWORD PTR [rbp - 24], 1");                        // inspect the descending-direction bit
    emitter.instruction("jnz __rt_hsort_choose_desc");                          // descending reverses the choice
    emitter.instruction("cmp rax, 0");                                          // compare left against right for ascending order
    emitter.instruction("jle __rt_hsort_take_left");                            // take left on equality to preserve stability
    emitter.instruction("jmp __rt_hsort_take_right");                           // the right operand sorts first
    emitter.label("__rt_hsort_choose_desc");
    emitter.instruction("cmp rax, 0");                                          // compare left against right for descending order
    emitter.instruction("jge __rt_hsort_take_left");                            // take left on equality to preserve stability

    emitter.label("__rt_hsort_take_right");
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // select the current right-run entry
    emitter.instruction("mov QWORD PTR [rbp - 96], r10");                       // save the selected entry index
    emitter.instruction("mov r11, r10");                                        // copy the slot index before scaling
    emitter.instruction("shl r11, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add r11, QWORD PTR [rbp - 16]");                       // address the selected entry
    emitter.instruction("mov rax, QWORD PTR [r11 + 56]");                       // read its original successor before relinking
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // advance the right-run cursor
    emitter.instruction("sub QWORD PTR [rbp - 64], 1");                         // consume one right-run entry
    emitter.instruction("jmp __rt_hsort_append");                               // append the selected entry

    emitter.label("__rt_hsort_take_left");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // select the current left-run entry
    emitter.instruction("mov QWORD PTR [rbp - 96], r10");                       // save the selected entry index
    emitter.instruction("mov r11, r10");                                        // copy the slot index before scaling
    emitter.instruction("shl r11, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add r11, QWORD PTR [rbp - 16]");                       // address the selected entry
    emitter.instruction("mov rax, QWORD PTR [r11 + 56]");                       // read its original successor before relinking
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // advance the left-run cursor
    emitter.instruction("sub QWORD PTR [rbp - 56], 1");                         // consume one left-run entry

    emitter.label("__rt_hsort_append");
    emitter.instruction("mov r10, QWORD PTR [rbp - 96]");                       // reload the selected entry index
    emitter.instruction("cmp QWORD PTR [rbp - 104], 0");                        // is there a private order buffer?
    emitter.instruction("jne __rt_hsort_append_staged");                        // a user comparator records the order first
    emitter.instruction("mov r11, r10");                                        // copy the slot index before scaling
    emitter.instruction("shl r11, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add r11, QWORD PTR [rbp - 16]");                       // address the selected entry
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // reload the output tail index
    emitter.instruction("mov QWORD PTR [r11 + 48], rax");                       // selected entry prev = old output tail
    emitter.instruction("cmp rax, -1");                                         // is this the first output entry of the pass?
    emitter.instruction("je __rt_hsort_first");                                 // publish it as the output head
    emitter.instruction("shl rax, 6");                                          // convert the old tail index to an entry offset
    emitter.instruction("add rax, QWORD PTR [rbp - 16]");                       // address the previous output tail
    emitter.instruction("mov QWORD PTR [rax + 56], r10");                       // previous tail next = selected entry
    emitter.instruction("jmp __rt_hsort_tail");                                 // retain the existing output head
    emitter.label("__rt_hsort_first");
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");                       // output head = first selected entry
    emitter.label("__rt_hsort_tail");
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // output tail = selected entry
    emitter.instruction("jmp __rt_hsort_merge");                                // merge the remaining run entries
    emitter.label("__rt_hsort_append_staged");
    emitter.instruction("mov r11, QWORD PTR [rbp - 104]");                      // reload the private order buffer
    emitter.instruction("mov rax, QWORD PTR [rbp - 112]");                      // reload how many entries this pass has recorded
    emitter.instruction("mov QWORD PTR [r11 + rax * 8], r10");                  // record the selected slot without touching its links
    emitter.instruction("add QWORD PTR [rbp - 112], 1");                        // count the recorded entry
    emitter.instruction("jmp __rt_hsort_merge");                                // merge the remaining run entries

    emitter.label("__rt_hsort_run_done");
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // q now points to the following run pair
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // p = q for the next merge
    emitter.instruction("jmp __rt_hsort_run");                                  // process the next pair of runs

    emitter.label("__rt_hsort_pass_done");
    emitter.instruction("cmp QWORD PTR [rbp - 104], 0");                        // is there a private order buffer?
    emitter.instruction("jne __rt_hsort_relink_staged");                        // a user comparator publishes the recorded order now
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // reload the completed output tail
    emitter.instruction("mov r11, r10");                                        // copy the tail index before scaling
    emitter.instruction("shl r11, 6");                                          // convert the tail index to an entry offset
    emitter.instruction("add r11, QWORD PTR [rbp - 16]");                       // address the completed output tail
    emitter.instruction("mov QWORD PTR [r11 + 56], -1");                        // terminate the rebuilt forward chain
    emitter.instruction("jmp __rt_hsort_relink_done");                          // the in-place pass already linked every entry
    emitter.label("__rt_hsort_relink_staged");
    emitter.instruction("xor r10, r10");                                        // start relinking at the first recorded entry
    emitter.label("__rt_hsort_relink");
    emitter.instruction("cmp r10, QWORD PTR [rbp - 112]");                      // have all recorded entries been linked?
    emitter.instruction("jge __rt_hsort_relink_done");                          // publish the completed chain
    emitter.instruction("mov r11, QWORD PTR [rbp - 104]");                      // reload the private order buffer
    emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8]");                  // load this position's slot index
    emitter.instruction("mov rcx, rax");                                        // copy the slot index before scaling
    emitter.instruction("shl rcx, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add rcx, QWORD PTR [rbp - 16]");                       // address the entry
    emitter.instruction("test r10, r10");                                       // the first entry has no predecessor
    emitter.instruction("jz __rt_hsort_relink_head");                           // store the head sentinel
    emitter.instruction("mov rdx, r10");                                        // copy the position before stepping back
    emitter.instruction("sub rdx, 1");                                          // the predecessor occupies the previous slot
    emitter.instruction("mov rdx, QWORD PTR [r11 + rdx * 8]");                  // load the predecessor slot index
    emitter.instruction("jmp __rt_hsort_relink_prev");                          // store that predecessor
    emitter.label("__rt_hsort_relink_head");
    emitter.instruction("mov rdx, -1");                                         // the head's prev link is the end sentinel
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // remember the pass head
    emitter.label("__rt_hsort_relink_prev");
    emitter.instruction("mov QWORD PTR [rcx + 48], rdx");                       // publish the prev link
    emitter.instruction("mov rdx, r10");                                        // copy the position before stepping forward
    emitter.instruction("add rdx, 1");                                          // the successor occupies the next slot
    emitter.instruction("cmp rdx, QWORD PTR [rbp - 112]");                      // is this the final recorded entry?
    emitter.instruction("je __rt_hsort_relink_tail");                           // store the tail sentinel
    emitter.instruction("mov rdx, QWORD PTR [r11 + rdx * 8]");                  // load the successor slot index
    emitter.instruction("jmp __rt_hsort_relink_next");                          // store that successor
    emitter.label("__rt_hsort_relink_tail");
    emitter.instruction("mov rdx, -1");                                         // the tail's next link is the end sentinel
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // remember the pass tail
    emitter.label("__rt_hsort_relink_next");
    emitter.instruction("mov QWORD PTR [rcx + 56], rdx");                       // publish the next link
    emitter.instruction("add r10, 1");                                          // advance to the next recorded entry
    emitter.instruction("jmp __rt_hsort_relink");                               // continue relinking the finished pass
    emitter.label("__rt_hsort_relink_done");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer
    emitter.instruction("mov r11, QWORD PTR [rbp - 72]");                       // reload the completed output head
    emitter.instruction("mov QWORD PTR [r10 + 24], r11");                       // publish the pass head in the table header
    emitter.instruction("mov r11, QWORD PTR [rbp - 80]");                       // reload the completed output tail
    emitter.instruction("mov QWORD PTR [r10 + 32], r11");                       // publish the pass tail in the table header
    emitter.instruction("cmp QWORD PTR [rbp - 88], 1");                         // one run means the list is fully sorted
    emitter.instruction("jle __rt_hsort_finish");                               // finish after the converged pass
    emitter.instruction("shl QWORD PTR [rbp - 32], 1");                         // double the run width for the next pass
    emitter.instruction("jmp __rt_hsort_pass");                                 // merge adjacent wider runs

    emitter.label("__rt_hsort_finish");
    emitter.instruction("mov rsp, rbp");                                        // release the merge-sort frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return with the table reordered in place
}

/// Emits the comparator that reads two entry operands and applies the selected PHP rule.
///
/// Input `rdi`/`rsi` are the left/right entry addresses and `rdx` the mode. The user paths call
/// the comparator in `r12` with the capture environment in `r13`. The boxed-key path (mode bit 4)
/// also requires `rcx` to hold the entry's two in-flight box slots; it keeps that address at
/// `rbp - 56` across the comparator call, since no register in `r13`-`r15` survives it.
fn emit_compare_entries(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_compare_entries ---");
    emitter.label_global("__rt_hash_sort_compare_entries");
    // -- set up the frame and keep both entries --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the comparison frame pointer
    emitter.instruction("sub rsp, 80");                                         // allocate the aligned comparison frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save the right entry address
    emitter.instruction("mov QWORD PTR [rbp - 72], rdi");                       // save the left entry address
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the comparison mode
    emitter.instruction("test rdx, 4");                                         // bit 2 selects a user comparator
    emitter.instruction("jnz __rt_hsort_cmp_user");                             // user sorts call the comparator instead of PHP's table
    emitter.instruction("mov rsi, rdx");                                        // pass the mode to the left operand reader
    emitter.instruction("call __rt_hash_sort_triple");                          // materialize the left comparison triple
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the left runtime tag
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the left low payload word
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // save the left high payload word
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the right entry address
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the comparison mode
    emitter.instruction("call __rt_hash_sort_triple");                          // materialize the right comparison triple
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the right runtime tag
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                       // save the right low payload word
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // save the right high payload word
    emitter.instruction("test QWORD PTR [rbp - 16], 2");                        // inspect the key/value mode bit
    emitter.instruction("jnz __rt_hsort_cmp_value");                            // value sorts use PHP comparison
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // pass the left normalized key payload
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // pass the left key length or integer sentinel
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // pass the right normalized key payload
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // pass the right key length or integer sentinel
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // reload the mode word for its comparator selector
    emitter.instruction(&format!(
        "shr r8, {}",
        super::KEY_COMPARATOR_SHIFT
    ));                                                                         // nothing rides above the selector, so a shift isolates it
    emitter.instruction("jz __rt_hsort_cmp_key_regular");                       // an omitted or SORT_REGULAR flag keeps the original comparator
    emitter.instruction("call __rt_key_compare_flagged");                       // apply the ordering PHP's $flags selected
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // skip the general value comparator
    emitter.label("__rt_hsort_cmp_key_regular");
    emitter.instruction("call __rt_key_compare_regular");                       // apply exact SORT_REGULAR key ordering
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // skip the general value comparator
    emitter.label("__rt_hsort_cmp_value");
    emitter.instruction("test QWORD PTR [rbp - 16], 8");                        // bit 3 compares integer decimals, not numeric magnitude
    emitter.instruction("jnz __rt_hsort_cmp_nat");                              // integer natsort uses the decimal spelling
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the left runtime tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // pass the left low payload word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // pass the left high payload word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // pass the right runtime tag
    emitter.instruction("mov r8, QWORD PTR [rbp - 56]");                        // pass the right low payload word
    emitter.instruction("mov r9, QWORD PTR [rbp - 64]");                        // pass the right high payload word
    // -- a value in a PHP reference cell can be rewritten by __toString(), so pass the cell --
    emitter.instruction("xor r10d, r10d");                                      // the left operand has no storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the left entry
    emitter.instruction("cmp QWORD PTR [rax + 40], 11");                        // does it belong to a reference set?
    emitter.instruction("cmove r10, QWORD PTR [rax + 24]");                     // then pass its reference cell
    emitter.instruction("xor r11d, r11d");                                      // the right operand has no storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the right entry
    emitter.instruction("cmp QWORD PTR [rax + 40], 11");                        // does it belong to a reference set?
    emitter.instruction("cmove r11, QWORD PTR [rax + 24]");                     // then pass its reference cell
    emitter.instruction("call __rt_php_sort_compare_refs");                     // apply PHP's sorting order
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // value comparison is complete
    emitter.label("__rt_hsort_cmp_nat");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // load the left integer value
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // load the right integer value
    emitter.instruction("test rax, rax");                                       // is the left decimal negative?
    emitter.instruction("js __rt_hsort_nat_left_neg");                          // a negative decimal sorts before a non-negative one
    emitter.instruction("test rcx, rcx");                                       // is the right decimal the only negative?
    emitter.instruction("js __rt_hsort_nat_gt");                                // then the left value sorts later
    emitter.instruction("cmp rax, rcx");                                        // both are non-negative, so numeric order matches
    emitter.instruction("jl __rt_hsort_nat_lt");                                // the smaller magnitude comes first
    emitter.instruction("jg __rt_hsort_nat_gt");                                // the larger magnitude comes later
    emitter.instruction("jmp __rt_hsort_nat_eq");                               // equal values compare equal
    emitter.label("__rt_hsort_nat_left_neg");
    emitter.instruction("test rcx, rcx");                                       // is only the left value negative?
    emitter.instruction("jns __rt_hsort_nat_lt");                               // then it sorts first
    emitter.instruction("cmp rax, rcx");                                        // both are negative, so the smaller magnitude comes first
    emitter.instruction("jl __rt_hsort_nat_gt");                                // the more negative value has the larger magnitude
    emitter.instruction("jg __rt_hsort_nat_lt");                                // the less negative value comes first
    emitter.label("__rt_hsort_nat_eq");
    emitter.instruction("xor eax, eax");                                        // equal integers compare equal
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // return that result
    emitter.label("__rt_hsort_nat_lt");
    emitter.instruction("mov rax, -1");                                         // the left decimal spelling sorts first
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // return that result
    emitter.label("__rt_hsort_nat_gt");
    emitter.instruction("mov rax, 1");                                          // the right decimal spelling sorts first
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // return that result
    emitter.label("__rt_hsort_cmp_user");
    emitter.instruction("test rdx, 16");                                        // bit 4 hands the comparator boxed operands
    emitter.instruction("jnz __rt_hsort_cmp_user_boxed");                       // box both operands before calling the comparator
    emitter.instruction("test rdx, 2");                                         // bit 1 selects entry values; otherwise the comparator sees keys
    emitter.instruction("jnz __rt_hsort_cmp_user_value");                       // load value payload words for uasort
    emitter.instruction("mov rax, QWORD PTR [rdi + 8]");                        // load the left integer key
    emitter.instruction("mov rsi, QWORD PTR [rsi + 8]");                        // load the right integer key
    emitter.instruction("jmp __rt_hsort_cmp_user_call");                        // call the comparator with the two keys
    emitter.label("__rt_hsort_cmp_user_value");
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // load the left value payload word
    emitter.instruction("mov rsi, QWORD PTR [rsi + 24]");                       // load the right value payload word
    emitter.label("__rt_hsort_cmp_user_call");
    emitter.instruction("mov rdi, rax");                                        // pass the left operand in the first argument register
    emitter.instruction("test r13, r13");                                       // check whether this comparator captures an environment
    emitter.instruction("jz __rt_hsort_cmp_user_go");                           // keep the two-argument ABI when the comparator captures nothing
    emitter.instruction("mov rdx, r13");                                        // pass the capture environment after the compared pair
    emitter.label("__rt_hsort_cmp_user_go");
    emitter.instruction("call r12");                                            // call the user comparator; its signed result is the order
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // restore the comparison frame and return that result
    emitter.label("__rt_hsort_cmp_user_boxed");
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // keep the entry's box slots in this frame: no register survives the comparator
    emitter.instruction("test QWORD PTR [rbp - 16], 64");                       // does the comparator take PHP's $flags word?
    emitter.instruction("jnz __rt_hsort_cmp_user_refs");                        // then it reads its operands by reference
    emit_box_entry_operand_x86_64(emitter, "left");
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the boxed left key
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the entry's box slots
    emitter.instruction("mov QWORD PTR [r10], rax");                            // record the left box in the sort entry's frame
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the right entry address
    emit_box_entry_operand_x86_64(emitter, "right");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the boxed right key
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the entry's box slots
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // record the right box in the sort entry's frame
    emitter.instruction("mov rsi, rax");                                        // pass the boxed right key as the second argument
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // pass the boxed left key as the first argument
    emitter.instruction("test r13, r13");                                       // check whether this comparator captures an environment
    emitter.instruction("jz __rt_hsort_cmp_user_boxed_go");                     // keep the two-argument ABI when the comparator captures nothing
    emitter.instruction("mov rdx, r13");                                        // pass the capture environment after the compared pair
    emitter.label("__rt_hsort_cmp_user_boxed_go");
    emitter.instruction("call r12");                                            // call the user comparator with the borrowed boxes
    emitter.label("__rt_hsort_cmp_user_boxed_return");
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the signed order across the releases
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the boxed left key
    emitter.instruction("call __rt_decref_mixed");                              // release the left box
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the boxed right key
    emitter.instruction("call __rt_decref_mixed");                              // release the right box
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the entry's box slots from this frame
    emitter.instruction("mov QWORD PTR [r10], 0");                              // no left key box is in flight any more
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // no right key box is in flight any more
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // return the comparator's signed order
    emitter.instruction("jmp __rt_hsort_cmp_done");                             // restore the comparison frame
    emit_reference_operands_x86_64(emitter);
    emitter.label("__rt_hsort_cmp_done");
    emitter.instruction("mov rsp, rbp");                                        // release the comparison frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the signed comparison result in rax
}

/// Calls a `$flags` comparator with the address of each operand's storage.
///
/// A reference entry passes its cell, so the comparator reads what a `__toString()` left there;
/// any other entry passes its in-flight box slot.
fn emit_reference_operands_x86_64(emitter: &mut Emitter) {
    emitter.label("__rt_hsort_cmp_user_refs");
    // -- release the boxes a thrown comparison of this pair left behind --
    for box_offset in [0, 8] {
        emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                   // reload the entry's box slots
        emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {box_offset}]")); // take the stale box, if any
        emitter.instruction(&format!("mov QWORD PTR [r10 + {box_offset}], 0")); // forget it before releasing it
        emitter.instruction("call __rt_decref_mixed");                          // a null slot is ignored
    }
    for (side, entry, slot, box_offset) in [("left", 72, 32, 0), ("right", 8, 40, 8)] {
        let boxed = format!("__rt_hsort_ref_{side}_boxed");
        let ready = format!("__rt_hsort_ref_{side}_ready");
        // -- pick this operand's storage --
        emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {entry}]"));    // reload the entry address
        emitter.instruction("cmp QWORD PTR [rdi + 40], 11");                    // does it belong to a reference set?
        emitter.instruction(&format!("jne {boxed}"));                           // a plain value is boxed
        emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                   // pass the reference cell itself
        emitter.instruction(&format!("mov QWORD PTR [rbp - {slot}], 0"));       // there is no box to release
        emitter.instruction(&format!("jmp {ready}"));                           // keep that address
        emitter.label(&boxed);
        emit_box_entry_operand_x86_64(emitter, &format!("ref_{side}"));
        emitter.instruction(&format!("mov QWORD PTR [rbp - {slot}], rax"));     // save the box to release
        emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                   // reload the entry's box slots
        emitter.instruction(&format!("mov QWORD PTR [r10 + {box_offset}], rax")); // record it for a throwing comparison
        emitter.instruction(&format!("lea rax, [r10 + {box_offset}]"));         // pass the slot holding it
        emitter.label(&ready);
        if side == "left" {
            emitter.instruction("mov QWORD PTR [rbp - 24], rax");               // keep the left operand's address
        }
    }
    emitter.instruction("mov rsi, rax");                                        // pass the right operand's address
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the left operand's address
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the entry's box slots
    emitter.instruction("mov rdx, QWORD PTR [r10 - 16]");                       // the sort entry keeps the flags below those slots
    emitter.instruction("cmp QWORD PTR [rip + _rt_compare_skip_to_string], 0"); // has a comparison of this sort thrown?
    emitter.instruction("je __rt_hsort_cmp_user_refs_go");                      // an ordinary comparison keeps PHP's flags
    emitter.instruction("or rdx, 256");                                         // the comparator then converts no object
    emitter.label("__rt_hsort_cmp_user_refs_go");
    emitter.instruction("call r12");                                            // call the comparator
    emitter.instruction("jmp __rt_hsort_cmp_user_boxed_return");                // release the boxes and return its order
}

/// Boxes the operand of the entry at `rdi` into a new Mixed cell returned in `rax`.
///
/// Mode bit 1, saved at `[rbp - 16]`, selects the entry's value instead of its key. `side`
/// keeps the labels of the two call sites apart.
fn emit_box_entry_operand_x86_64(emitter: &mut Emitter, side: &str) {
    let key = format!("__rt_hsort_box_key_{side}");
    let done = format!("__rt_hsort_box_done_{side}");
    // -- box the entry's key or value as a comparator operand --
    emitter.instruction("test QWORD PTR [rbp - 16], 2");                        // does this sort compare entry values?
    emitter.instruction(&format!("jz {key}"));                                  // a key sort boxes the entry key
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the mode to the operand reader
    emitter.instruction("call __rt_hash_sort_triple");                          // read the entry value as a tagged triple
    emitter.instruction("mov rsi, rdx");                                        // pass the high payload word to the boxer
    emitter.instruction("call __rt_mixed_from_value");                          // box the value into an owned Mixed cell
    emitter.instruction(&format!("jmp {done}"));                                // the value box is ready
    emitter.label(&key);
    emit_box_entry_key_x86_64(emitter);
    emitter.label(&done);
}

/// Boxes the key of the hash entry at `rdi` into a new Mixed cell returned in `rax`.
///
/// An integer key (high word `-1`) boxes with tag 0; any other key is a string whose low word
/// is its pointer and high word its length, boxed with tag 1 (copied into the cell).
fn emit_box_entry_key_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rsi, QWORD PTR [rdi + 16]");                       // load the key length or the integer-key sentinel
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // load the key's low word (integer or string pointer)
    emitter.instruction("mov eax, 1");                                          // runtime tag 1 = string key
    emitter.instruction("xor r10d, r10d");                                      // runtime tag 0 = integer key
    emitter.instruction("cmp rsi, -1");                                         // is this the integer-key sentinel?
    emitter.instruction("cmove rax, r10");                                      // select the integer tag for integer keys
    emitter.instruction("call __rt_mixed_from_value");                          // box the key into an owned Mixed cell
}

/// Emits the operand reader that maps an entry key or value to a PHP comparison triple.
fn emit_sort_triple(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_triple ---");
    emitter.label_global("__rt_hash_sort_triple");
    emitter.instruction("test rsi, 2");                                         // select entry value for value sorts
    emitter.instruction("jnz __rt_hsort_triple_value");                         // branch to the value payload reader
    emitter.instruction("mov rdx, QWORD PTR [rdi + 16]");                       // load key length or integer-key sentinel
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // load key pointer or integer payload
    emitter.instruction("cmp rdx, -1");                                         // test for a normalized integer key
    emitter.instruction("jne __rt_hsort_triple_key_str");                       // string keys retain pointer and length
    emitter.instruction("xor eax, eax");                                        // runtime tag zero denotes an integer
    emitter.instruction("mov rdi, r10");                                        // publish the integer key payload
    emitter.instruction("mov rdx, -1");                                         // retain the integer-key sentinel
    emitter.instruction("ret");                                                 // return the integer key triple
    emitter.label("__rt_hsort_triple_key_str");
    emitter.instruction("mov eax, 1");                                          // runtime tag one denotes a string
    emitter.instruction("mov rdi, r10");                                        // publish the borrowed string key pointer
    emitter.instruction("ret");                                                 // return the borrowed string key triple
    emitter.label("__rt_hsort_triple_value");
    emitter.instruction("mov r11, QWORD PTR [rdi + 40]");                       // load the per-entry value tag
    emitter.instruction("mov r10, QWORD PTR [rdi + 24]");                       // load the low value payload word
    emitter.instruction("mov rdx, QWORD PTR [rdi + 32]");                       // load the high value payload word
    emitter.instruction("cmp r11, 11");                                         // does this entry belong to a PHP reference set?
    emitter.instruction("jne __rt_hsort_triple_value_tagged");                  // ordinary entries already carry a value payload
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // sort the value the reference cell owns, not the cell
    emitter.instruction("jmp __rt_hsort_triple_value_boxed");                   // the referenced payload is always a boxed Mixed value
    emitter.label("__rt_hsort_triple_value_tagged");
    emitter.instruction("cmp r11, 7");                                          // test whether the entry holds a boxed Mixed cell
    emitter.instruction("je __rt_hsort_triple_value_boxed");                    // boxed values need unboxing
    emitter.instruction("mov rax, r11");                                        // publish the concrete runtime tag
    emitter.instruction("mov rdi, r10");                                        // publish the borrowed low payload word
    emitter.instruction("ret");                                                 // return the borrowed unboxed value triple
    emitter.label("__rt_hsort_triple_value_boxed");
    emitter.instruction("mov rax, r10");                                        // pass the borrowed Mixed cell to the unboxer
    emitter.instruction("jmp __rt_mixed_unbox");                                // tail-jump so the peeled triple returns directly
}

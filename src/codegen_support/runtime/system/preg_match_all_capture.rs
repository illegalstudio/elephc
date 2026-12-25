//! Purpose:
//! Emits the `__rt_preg_match_all_capture` runtime helper assembly for preg match all with a `$matches` matrix.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Builds the full php-src `preg_match_all()` capture matrix: PATTERN_ORDER groups matches per capture
//!   group, SET_ORDER groups captures per match. OFFSET_CAPTURE stores `[string, offset]` pairs and
//!   UNMATCHED_AS_NULL stores null for unmatched groups; both force boxed Mixed row slots.
//! - A two-pass strategy first counts matches, then refills the matrix, mirroring `__rt_preg_match_all`.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// PHP `PREG_SET_ORDER` flag bit (php_pcre.h).
const PREG_SET_ORDER: i64 = 2;
/// PHP `PREG_OFFSET_CAPTURE` flag bit (php_pcre.h).
const PREG_OFFSET_CAPTURE: i64 = 256;
/// PHP `PREG_UNMATCHED_AS_NULL` flag bit (php_pcre.h).
const PREG_UNMATCHED_AS_NULL: i64 = 512;
/// Internal flag bit telling the helper to skip matrix construction (count-only callers).
const SKIP_MATRIX: i64 = 1 << 29;

/// Stack-slot layout shared by both architecture variants of the capture-matrix helper.
struct CapStack {
    regmatches_ptr: usize,
    nmatch: usize,
    subject_ptr: usize,
    subject_len: usize,
    php_flags: usize,
    pcre2_flags: usize,
    stripped_ptr: usize,
    stripped_len: usize,
    offset_arg: usize,
    start_ptr: usize,
    start_rel: usize,
    remaining: usize,
    cur_pos: usize,
    match_count: usize,
    outer: usize,
    row_ptrs: usize,
    row: usize,
    cell: usize,
    pair: usize,
    i_idx: usize,
    g_idx: usize,
    piece_ptr: usize,
    piece_len: usize,
    piece_abs: usize,
    unmatched: usize,
    stack_size: usize,
}

impl CapStack {
    fn new(regex_t_size: usize) -> Self {
        let regmatches_ptr = regex_t_size;
        let nmatch = regmatches_ptr + 8;
        let subject_ptr = nmatch + 8;
        let subject_len = subject_ptr + 8;
        let php_flags = subject_len + 8;
        let pcre2_flags = php_flags + 8;
        let stripped_ptr = pcre2_flags + 8;
        let stripped_len = stripped_ptr + 8;
        let offset_arg = stripped_len + 8;
        let start_ptr = offset_arg + 8;
        let start_rel = start_ptr + 8;
        let remaining = start_rel + 8;
        let cur_pos = remaining + 8;
        let match_count = cur_pos + 8;
        let outer = match_count + 8;
        let row_ptrs = outer + 8;
        let row = row_ptrs + 8;
        let cell = row + 8;
        let pair = cell + 8;
        let i_idx = pair + 8;
        let g_idx = i_idx + 8;
        let piece_ptr = g_idx + 8;
        let piece_len = piece_ptr + 8;
        let piece_abs = piece_len + 8;
        let unmatched = piece_abs + 8;
        let stack_size = (unmatched + 8 + 15) & !15;
        Self {
            regmatches_ptr,
            nmatch,
            subject_ptr,
            subject_len,
            php_flags,
            pcre2_flags,
            stripped_ptr,
            stripped_len,
            offset_arg,
            start_ptr,
            start_rel,
            remaining,
            cur_pos,
            match_count,
            outer,
            row_ptrs,
            row,
            cell,
            pair,
            i_idx,
            g_idx,
            piece_ptr,
            piece_len,
            piece_abs,
            unmatched,
            stack_size,
        }
    }
}

/// __rt_preg_match_all_capture: count all matches and build the php-src `$matches` matrix.
/// Input:  x1=pattern ptr, x2=pattern len, x3=subject ptr, x4=subject len, x5=PHP flags, x6=offset (ARM64)
///         rdi/rsi/rdx/rcx/r8/r9 hold the same six arguments on x86_64.
/// Output: x0/rax = match count, x1/rdx = outer matrix array pointer (0 when SKIP_MATRIX is set).
pub(crate) fn emit_preg_match_all_capture(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_match_all_capture_linux_x86_64(emitter);
        return;
    }
    emit_preg_match_all_capture_arm64(emitter);
}

/// Emits x86_64 code that stamps an indexed array as boxed-Mixed slots.
pub(super) fn emit_stamp_mixed_x86_64(emitter: &mut Emitter, array_reg: &str) {
    emitter.instruction(&format!("mov r10, QWORD PTR [{} - 8]", array_reg));    // load indexed-array packed kind word
    emitter.instruction(&format!(
        "mov r8, 0x{:x}",
        crate::codegen_support::sentinels::x86_64_heap_kind_word(0x80ff)
    ));                                                                         // preserve heap magic, indexed kind, and COW flag
    emitter.instruction("and r10, r8");                                         // clear stale value_type bits
    emitter.instruction("or r10, 0x700");                                       // stamp runtime value_type 7 = boxed Mixed
    emitter.instruction(&format!("mov QWORD PTR [{} - 8], r10", array_reg));    // store boxed-Mixed metadata
}

/// Emits ARM64 code that stamps an indexed array as boxed-Mixed slots.
/// Emits ARM64 code that stamps an indexed array as boxed-Mixed slots.
pub(super) fn emit_stamp_indexed_array_mixed_arm64(emitter: &mut Emitter, array_reg: &str) {
    emitter.instruction(&format!("ldr x10, [{array_reg}, #-8]"));               // load indexed-array packed kind word
    emitter.instruction("mov x11, #0x80ff");                                    // preserve indexed-array kind and persistent COW flag
    emitter.instruction("and x10, x10, x11");                                   // clear stale value_type bits
    emitter.instruction("mov x11, #7");                                         // runtime value_type 7 = boxed Mixed
    emitter.instruction("lsl x11, x11, #8");                                    // move Mixed tag into packed kind word
    emitter.instruction("orr x10, x10, x11");                                   // combine stable metadata with Mixed tag
    emitter.instruction(&format!("str x10, [{array_reg}, #-8]"));               // store boxed-Mixed indexed-array metadata
}

/// Emits x86_64 code that stamps an indexed array as boxed-Mixed slots.
pub(super) fn emit_stamp_indexed_array_mixed_x86_64(emitter: &mut Emitter, array_reg: &str) {
    emitter.instruction(&format!("mov r10, QWORD PTR [{} - 8]", array_reg));    // load indexed-array packed kind word
    emitter.instruction(&format!(
        "mov r8, 0x{:x}",
        crate::codegen_support::sentinels::x86_64_heap_kind_word(0x80ff)
    ));                                                                         // preserve heap magic, indexed kind, and COW flag
    emitter.instruction("and r10, r8");                                         // clear stale value_type bits
    emitter.instruction("or r10, 0x700");                                       // stamp runtime value_type 7 = boxed Mixed
    emitter.instruction(&format!("mov QWORD PTR [{} - 8], r10", array_reg));    // store boxed-Mixed indexed-array metadata
}

pub(super) fn emit_stamp_mixed_arm64(emitter: &mut Emitter, array_reg: &str) {
    emitter.instruction(&format!("ldr x10, [{}, #-8]", array_reg));             // load indexed-array packed kind word
    emitter.instruction("mov x11, #0x80ff");                                    // preserve indexed-array kind and persistent COW flag
    emitter.instruction("and x10, x10, x11");                                   // clear stale value_type bits
    emitter.instruction("mov x11, #7");                                         // runtime value_type 7 = boxed Mixed
    emitter.instruction("lsl x11, x11, #8");                                    // move Mixed tag into packed kind word
    emitter.instruction("orr x10, x10, x11");                                   // merge Mixed tag into kind word
    emitter.instruction(&format!("str x10, [{}, #-8]", array_reg));             // store boxed-Mixed metadata
}

/// Emits an x86_64 regoff_t load from a computed regmatch slot pointer.
fn emit_load_regoff_x86_64(emitter: &mut Emitter, dst: &str, addr: &str, extra_off: usize, regmatch_size: usize) {
    let suffix = if extra_off == 0 {
        String::new()
    } else {
        format!(" + {}", extra_off)
    };
    if regmatch_size == 16 {
        emitter.instruction(&format!("mov {}, QWORD PTR [{}]{}", dst, addr, suffix)); // mov
    } else {
        emitter.instruction(&format!("movsxd {}, DWORD PTR [{}]{}", dst, addr, suffix)); // movsxd
    }
}

/// Target-specific implementation of `__rt_preg_match_all_capture` for Linux x86_64.
/// Uses the System V AMD64 ABI: pattern ptr/len in rdi/rsi, subject ptr/len in rdx/rcx,
/// PHP flags in r8, start offset in r9. Returns the match count in rax and the outer
/// matrix array pointer in rdx.
fn emit_preg_match_all_capture_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_size = emitter.platform.regmatch_t_size();
    let re_nsub_off = emitter.platform.regex_re_nsub_offset();
    let rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let st = CapStack::new(regex_t_size);

    let load_rm_eo_slot0 = if regmatch_size == 16 {
        format!("mov r11, QWORD PTR [r10 + {}]", rm_eo_off)
    } else {
        format!("movsxd r11, DWORD PTR [r10 + {}]", rm_eo_off)
    };
    let load_rm_so_slot0 = if regmatch_size == 16 {
        "mov r14, QWORD PTR [r10]".to_string()
    } else {
        "movsxd r14, DWORD PTR [r10]".to_string()
    };

    emitter.blank();
    emitter.comment("--- runtime: preg_match_all_capture ---");
    emitter.label_global("__rt_preg_match_all_capture");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving capture-matrix scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for regex_t and spill slots
    emitter.instruction(&format!("sub rsp, {}", st.stack_size));                // reserve aligned local storage
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", st.subject_ptr)); // preserve subject ptr
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", st.subject_len)); // preserve subject len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", st.php_flags)); // preserve PHP PREG flags
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.offset_arg)); // preserve start offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.regmatches_ptr)); // regmatch vector starts unallocated
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.row_ptrs));  // row pointer vector starts unallocated
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.outer));     // outer matrix starts empty
    emitter.instruction("mov rax, rdi");                                        // move pattern ptr into the delimiter-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move pattern len into the delimiter-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip delimiters and gather PCRE2 compile flags
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.stripped_ptr)); // preserve stripped pattern ptr
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", st.stripped_len)); // preserve stripped pattern len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", st.pcre2_flags)); // preserve PCRE2 compile flags
    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("lea rdi, [rsp]");                                      // pass local regex_t storage to regcomp_len
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.stripped_ptr)); // stripped pattern ptr
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.stripped_len)); // stripped pattern len
    emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", st.pcre2_flags)); // PCRE2 compile flags
    emitter.bl_c("pcre2_regcomp_len"); // compile the length-explicit PCRE pattern
    emitter.instruction("test eax, eax");                                       // did compilation succeed?
    emitter.instruction("jnz __rt_ma_cap_fail_linux_x86_64");                   // compile failure maps to zero matches and an empty matrix
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", re_nsub_off)); // load regex_t.re_nsub
    emitter.instruction("add r9, 1");                                           // include the full-match slot in the regmatch count
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.nmatch));   // save dynamic regmatch count
    emitter.instruction("mov rdi, r9");                                         // copy nmatch before scaling to a malloc byte count
    if regmatch_size == 16 {
        emitter.instruction("shl rdi, 4");                                      // malloc bytes = nmatch * 16-byte regmatch_t slots
    } else {
        emitter.instruction("shl rdi, 3");                                      // malloc bytes = nmatch * 8-byte regmatch_t slots
    }
    emitter.bl_c("malloc"); // allocate the regmatch_t vector for all capture groups
    emitter.instruction("test rax, rax");                                       // did malloc return a capture buffer?
    emitter.instruction("jz __rt_ma_cap_cleanup_fail_linux_x86_64");            // allocation failure frees regex_t and returns empty
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.regmatches_ptr)); // save regmatch vector pointer

                                                                                // -- resolve the start offset (negative offsets count from the subject end, clamped to zero) --

    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.offset_arg)); // load requested start offset
    emitter.instruction("test rax, rax");                                       // is the offset negative?
    emitter.instruction("jns __rt_ma_cap_off_nonneg_linux_x86_64");             // non-negative offsets skip the from-end adjustment
    emitter.instruction("mov r11, -9223372036854775808");                       // load PHP_INT_MIN

    emitter.instruction("cmp rax, r11");                                        // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("je __rt_ma_cap_off_min_linux_x86_64");                 // branch to the ValueError throw path

    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_len)); // subject length for from-end offsets
    emitter.instruction("add rax, r10");                                        // negative offset counts from the subject end
    emitter.instruction("test rax, rax");                                       // still negative after adjustment?
    emitter.instruction("jns __rt_ma_cap_off_nonneg_linux_x86_64");             // keep the adjusted offset
    emitter.instruction("xor eax, eax");                                        // clamp offsets before the subject start to zero
    emitter.label("__rt_ma_cap_off_nonneg_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_len)); // reload subject length
    emitter.instruction("cmp rax, r10");                                        // does the offset exceed the subject length?
    emitter.instruction("jg __rt_ma_cap_off_overflow_linux_x86_64");            // positive overflow returns false + PREG_INTERNAL_ERROR

    emitter.label("__rt_ma_cap_off_ok_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.start_rel)); // save start offset relative to subject begin
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_ptr)); // load subject base pointer
    emitter.instruction("add r10, rax");                                        // start cursor = subject base + offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.start_ptr)); // save absolute start cursor
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_len)); // reload subject length
    emitter.instruction("sub r10, rax");                                        // remaining bytes after the start offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.remaining)); // save remaining length
    emitter.instruction("jmp __rt_ma_cap_off_done_linux_x86_64");               // skip the offset error paths

    emitter.label("__rt_ma_cap_off_overflow_linux_x86_64");
    emitter.instruction("mov edi, 1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("call elephc_pcre2_set_last_error");                    // record the overflow for preg_last_error()

    emitter.instruction("jmp __rt_ma_cap_fail_linux_x86_64");                   // positive overflow → false + empty matrix

    emitter.label("__rt_ma_cap_off_min_linux_x86_64");
    emitter.instruction(&format!("add rsp, {}", st.stack_size));                // release the frame before the ValueError throw

    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_all_offset_min_msg",
        81,
    );
    emitter.label("__rt_ma_cap_off_done_linux_x86_64");

    // -- pass 1: count matches with php-src's empty-match /g protocol --
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.match_count)); // match count = 0
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.start_ptr)); // cursor starts at the resolved start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.cur_pos)); // save current cursor
    emitter.label("__rt_ma_cap_count_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.cur_pos));  // current cursor
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_ptr)); // subject base
    emitter.instruction("sub r9, r10");                                         // cursor offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.subject_len)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the cursor
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction("mov ecx, 1");                                          // nmatch = 1, only the overall extent is needed
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch buffer
    emitter.instruction("xor r9d, r9d");                                        // eflags = 0
    emitter.bl_c("pcre2_regexec_len"); // execute at the current cursor
    emitter.instruction("test eax, eax");                                       // match found?
    emitter.instruction("jnz __rt_ma_cap_count_done_linux_x86_64");             // no more matches
    emitter.label("__rt_ma_cap_count_record_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.match_count)); // reload count
    emitter.instruction("add r9, 1");                                           // increment
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.match_count)); // save count
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch slot 0 base
    emitter.instruction(&load_rm_so_slot0);                                     // r14 = rm_so of the full match
    emitter.instruction(&load_rm_eo_slot0);                                     // r11 = rm_eo of the full match
    emitter.instruction("cmp r11, r14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("jne __rt_ma_cap_count_nonempty_linux_x86_64");         // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction("add r10, r11");                                        // empty-match end position = cursor + rm_eo (php-src start_offset = offsets[1])
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // cursor moves to the match end
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", st.subject_ptr)); // retry offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.subject_len)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the retry position
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction("mov rsi, r10");                                        // retry at the match end position
    emitter.instruction("mov ecx, 1");                                          // nmatch = 1
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch buffer
    emitter.instruction("mov r9, 0x80000008");                                  // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len"); // retry anchored non-empty at the match end
    emitter.instruction("test eax, eax");                                       // non-empty match at the same offset?
    emitter.instruction("jz __rt_ma_cap_count_record_linux_x86_64");            // record the retry match and advance past it
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // reload the cursor (the retry call clobbered r10)
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", st.subject_ptr)); // retry offset relative to the subject
    emitter.instruction(&format!("cmp r9, QWORD PTR [rsp + {}]", st.subject_len)); // already at the subject end?
    emitter.instruction("jge __rt_ma_cap_count_done_linux_x86_64");             // empty match at the end terminates the loop
    emitter.instruction("add r10, 1");                                          // advance one byte past the empty match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // save advanced cursor
    emitter.instruction("jmp __rt_ma_cap_count_loop_linux_x86_64");             // continue counting
    emitter.label("__rt_ma_cap_count_nonempty_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // reload cursor
    emitter.instruction("add r10, r11");                                        // advance to rm_eo
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // save advanced cursor
    emitter.instruction("jmp __rt_ma_cap_count_loop_linux_x86_64");             // continue counting
    emitter.label("__rt_ma_cap_count_done_linux_x86_64");

    // -- skip matrix construction for count-only callers --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", SKIP_MATRIX));                  // count-only internal bit set?
    emitter.instruction("jnz __rt_ma_cap_build_done_linux_x86_64");             // skip the matrix build

    // -- allocate the outer matrix array of boxed rows --
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.match_count)); // match count
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_SET_ORDER));               // SET_ORDER or PATTERN_ORDER?
    emitter.instruction("jnz __rt_ma_cap_outer_set_linux_x86_64");              // SET_ORDER sizes the outer array by match count
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.nmatch));  // PATTERN_ORDER sizes by capture-group count
    emitter.instruction("jmp __rt_ma_cap_outer_alloc_linux_x86_64");            // jmp __rt_ma_cap_outer_alloc_linux_x86_64
    emitter.label("__rt_ma_cap_outer_set_linux_x86_64");
    emitter.instruction("mov rdi, r10");                                        // SET_ORDER outer capacity = match count
    emitter.label("__rt_ma_cap_outer_alloc_linux_x86_64");
    emitter.instruction("mov esi, 8");                                          // outer rows are raw nested-array pointers (value_type 4)
    emitter.instruction("call __rt_array_new");                                 // allocate the outer matrix array
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.outer));   // save outer array pointer

    // -- PATTERN_ORDER: pre-create one row array per capture group and push it into the outer array --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_SET_ORDER));               // is SET_ORDER set?
    emitter.instruction("jnz __rt_ma_cap_pass2_linux_x86_64");                  // SET_ORDER rows are created per match in pass 2
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.nmatch));  // row count = capture-group count
    emitter.instruction("shl rdi, 3");                                          // row pointer vector bytes
    emitter.bl_c("malloc"); // allocate the per-group row pointer vector
    emitter.instruction("test rax, rax");                                       // did malloc succeed?
    emitter.instruction("jz __rt_ma_cap_cleanup_fail_linux_x86_64");            // allocation failure frees everything
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row_ptrs)); // save row pointer vector
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.g_idx));     // group index = 0
    emitter.label("__rt_ma_cap_prow_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.nmatch));  // capture-group count
    emitter.instruction("cmp r9, r10");                                         // all groups handled?
    emitter.instruction("jge __rt_ma_cap_prow_done_linux_x86_64");              // done creating rows
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.match_count)); // row capacity = match count
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_OFFSET_CAPTURE));          // offset capture needs boxed rows?
    emitter.instruction("jnz __rt_ma_cap_prow_boxed_linux_x86_64");             // boxed row slots
    emitter.instruction(&format!("test r9, {}", PREG_UNMATCHED_AS_NULL));       // null capture needs boxed rows?
    emitter.instruction("jnz __rt_ma_cap_prow_boxed_linux_x86_64");             // boxed row slots
    emitter.instruction("mov esi, 16");                                         // plain rows store ptr/len string slots
    emitter.instruction("jmp __rt_ma_cap_prow_alloc_linux_x86_64");             // jmp __rt_ma_cap_prow_alloc_linux_x86_64
    emitter.label("__rt_ma_cap_prow_boxed_linux_x86_64");
    emitter.instruction("mov esi, 8");                                          // boxed rows store Mixed cell pointers
    emitter.label("__rt_ma_cap_prow_alloc_linux_x86_64");
    emitter.instruction("call __rt_array_new");                                 // allocate this group's row array (element stamps come from the push helpers)
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row));     // save row pointer
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.row_ptrs)); // row pointer vector base
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction("shl r9, 3");                                           // scale index to pointer slots
    emitter.instruction("add r10, r9");                                         // address this group's row pointer slot
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", st.row));     // reload row pointer
    emitter.instruction("mov QWORD PTR [r10], r11");                            // row_ptrs[g] = row
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.outer));   // outer array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.row));     // raw row pointer
    emitter.instruction("call __rt_array_push_refcounted");                     // retain and append the row (stamps value_type 4)
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.outer));   // save possibly-grown outer array
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.row));     // reload row pointer
    emitter.instruction("call __rt_decref_array");                              // drop the helper-owned reference after the array retained it
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction("add r9, 1");                                           // next group
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.g_idx));    // save group index
    emitter.instruction("jmp __rt_ma_cap_prow_loop_linux_x86_64");              // continue creating rows
    emitter.label("__rt_ma_cap_prow_done_linux_x86_64");

    // -- pass 2: refill the matrix row by row --
    emitter.label("__rt_ma_cap_pass2_linux_x86_64");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.start_ptr)); // reset cursor to the start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.cur_pos)); // save cursor
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.subject_len)); // reload subject length
    emitter.instruction(&format!("sub rax, QWORD PTR [rsp + {}]", st.start_rel)); // remaining = len - start offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.remaining)); // save remaining
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.i_idx));     // match index = 0
    emitter.label("__rt_ma_cap_pass2_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.cur_pos));  // current cursor
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.subject_ptr)); // subject base
    emitter.instruction("sub r9, r10");                                         // cursor offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.subject_len)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the cursor
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", st.nmatch));  // request all capture slots
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch vector
    emitter.instruction("xor r9d, r9d");                                        // eflags = 0
    emitter.bl_c("pcre2_regexec_len"); // execute at the current cursor
    emitter.instruction("test eax, eax");                                       // match found?
    emitter.instruction("jnz __rt_ma_cap_pass2_done_linux_x86_64");             // no more matches
    emitter.label("__rt_ma_cap_pass2_record_linux_x86_64");

    // -- SET_ORDER: create this match's row before filling its groups --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("jz __rt_ma_cap_srow_done_linux_x86_64");               // PATTERN_ORDER rows already exist
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.nmatch));  // row capacity = capture-group count
    emitter.instruction(&format!("test r9, {}", PREG_OFFSET_CAPTURE));          // boxed row?
    emitter.instruction("jnz __rt_ma_cap_srow_boxed_linux_x86_64");             // boxed row slots
    emitter.instruction(&format!("test r9, {}", PREG_UNMATCHED_AS_NULL));       // boxed row?
    emitter.instruction("jnz __rt_ma_cap_srow_boxed_linux_x86_64");             // boxed row slots
    emitter.instruction("mov esi, 16");                                         // plain ptr/len string slots
    emitter.instruction("jmp __rt_ma_cap_srow_alloc_linux_x86_64");             // jmp __rt_ma_cap_srow_alloc_linux_x86_64
    emitter.label("__rt_ma_cap_srow_boxed_linux_x86_64");
    emitter.instruction("mov esi, 8");                                          // boxed Mixed cell slots
    emitter.label("__rt_ma_cap_srow_alloc_linux_x86_64");
    emitter.instruction("call __rt_array_new");                                 // allocate this match's row (element stamps come from the push helpers)
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row));     // save this match's row
    emitter.label("__rt_ma_cap_srow_done_linux_x86_64");

    // -- fill every capture group of this match into the current row --
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.g_idx));     // group index = 0
    emitter.label("__rt_ma_cap_g_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.nmatch));  // capture-group count
    emitter.instruction("cmp r9, r10");                                         // all groups filled?
    emitter.instruction("jge __rt_ma_cap_g_done_linux_x86_64");                 // done with this match
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("jnz __rt_ma_cap_g_row_set_linux_x86_64");              // row already current
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.row_ptrs)); // row pointer vector base
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction("shl r9, 3");                                           // scale index to pointer slots
    emitter.instruction("add r10, r9");                                         // address this group's row pointer
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // row = row_ptrs[g]
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.row));     // save current row
    emitter.label("__rt_ma_cap_g_row_set_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch vector base
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    if regmatch_size == 16 {
        emitter.instruction("shl r9, 4");                                       // scale index by 16-byte regmatch_t stride
    } else {
        emitter.instruction("shl r9, 3");                                       // scale index by 8-byte regmatch_t stride
    }
    emitter.instruction("add r10, r9");                                         // r10 = &regmatch[g]
    emit_load_regoff_x86_64(emitter, "r14", "r10", 0, regmatch_size); // r14 = rm_so
    emit_load_regoff_x86_64(emitter, "r15", "r10", rm_eo_off, regmatch_size); // r15 = rm_eo
    emitter.instruction("cmp r14, 0");                                          // unmatched capture groups have negative rm_so
    emitter.instruction("jl __rt_ma_cap_unmatched_linux_x86_64");               // handle unmatched group
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction("add rax, r14");                                        // piece ptr = cursor + rm_so
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.piece_ptr)); // save piece ptr
    emitter.instruction("mov rax, r15");                                        // rm_eo
    emitter.instruction("sub rax, r14");                                        // piece len = rm_eo - rm_so
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.piece_len)); // save piece len
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction(&format!("sub rax, QWORD PTR [rsp + {}]", st.start_ptr)); // bytes consumed since the start
    emitter.instruction(&format!("add rax, QWORD PTR [rsp + {}]", st.start_rel)); // plus the start offset
    emitter.instruction("add rax, r14");                                        // absolute piece offset from the subject begin
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.piece_abs)); // save absolute offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.unmatched)); // matched flag = 0
    emitter.instruction("jmp __rt_ma_cap_fill_linux_x86_64");                   // store the capture value
    emitter.label("__rt_ma_cap_unmatched_linux_x86_64");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.start_ptr)); // empty piece points at subject start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.piece_ptr)); // save empty piece ptr
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.piece_len)); // empty piece length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], -1", st.piece_abs)); // unmatched offset sentinel -1
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 1", st.unmatched)); // matched flag = 1
    emitter.label("__rt_ma_cap_fill_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_OFFSET_CAPTURE));          // offset capture requested?
    emitter.instruction("jnz __rt_ma_cap_fill_pair_linux_x86_64");              // build a [string, offset] pair row
    emitter.instruction(&format!("test r9, {}", PREG_UNMATCHED_AS_NULL));       // boxed row mode?
    emitter.instruction("jnz __rt_ma_cap_fill_boxed_linux_x86_64");             // box the value as a Mixed cell
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.row));     // row array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.piece_ptr)); // piece ptr
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.piece_len)); // piece len
    emitter.instruction("call __rt_array_push_str");                            // append the plain string capture
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row));     // save possibly-grown row
    emitter.instruction("jmp __rt_ma_cap_g_next_linux_x86_64");                 // next group
    emitter.label("__rt_ma_cap_fill_boxed_linux_x86_64");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.unmatched)); // unmatched flag
    emitter.instruction("test rax, rax");                                       // unmatched group?
    emitter.instruction("jnz __rt_ma_cap_fb_null_linux_x86_64");                // box null instead of empty string
    emitter.instruction("mov rax, 1");                                          // runtime value tag 1 = string
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.piece_ptr)); // string payload ptr
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.piece_len)); // string payload len
    emitter.instruction("jmp __rt_ma_cap_fb_box_linux_x86_64");                 // jmp __rt_ma_cap_fb_box_linux_x86_64
    emitter.label("__rt_ma_cap_fb_null_linux_x86_64");
    emitter.instruction("mov rax, 8");                                          // runtime value tag 8 = null
    emitter.instruction("xor edi, edi");                                        // null has no payload
    emitter.instruction("xor esi, esi");                                        // null has no high word
    emitter.label("__rt_ma_cap_fb_box_linux_x86_64");
    emitter.instruction("call __rt_mixed_from_value");                          // box the capture value as a Mixed cell
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.cell));    // save boxed cell
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.row));     // row array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.cell));    // boxed cell
    emitter.instruction("call __rt_array_push_refcounted");                     // append the boxed cell to the row
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row));     // save possibly-grown row
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.cell));    // reload boxed cell
    emitter.instruction("call __rt_decref_mixed");                              // drop the helper-owned reference
    emitter.instruction("jmp __rt_ma_cap_g_next_linux_x86_64");                 // next group
    emitter.label("__rt_ma_cap_fill_pair_linux_x86_64");
    emitter.instruction("mov edi, 2");                                          // pair row capacity 2
    emitter.instruction("mov esi, 8");                                          // pair row stores boxed cells
    emitter.instruction("call __rt_array_new");                                 // allocate the [string, offset] pair row
    emit_stamp_mixed_x86_64(emitter, "rax"); // stamp boxed-Mixed slots
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.pair));    // save pair row pointer
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.unmatched)); // unmatched flag
    emitter.instruction("test rax, rax");                                       // unmatched group with offset capture?
    emitter.instruction("jnz __rt_ma_cap_fp_null_linux_x86_64");                // store null as the string half
    emitter.instruction("mov rax, 1");                                          // runtime value tag 1 = string
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.piece_ptr)); // string payload ptr
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.piece_len)); // string payload len
    emitter.instruction("jmp __rt_ma_cap_fp_box_linux_x86_64");                 // jmp __rt_ma_cap_fp_box_linux_x86_64
    emitter.label("__rt_ma_cap_fp_null_linux_x86_64");
    emitter.instruction("mov rax, 8");                                          // runtime value tag 8 = null
    emitter.instruction("xor edi, edi");                                        // null payload
    emitter.instruction("xor esi, esi");                                        // null high word
    emitter.label("__rt_ma_cap_fp_box_linux_x86_64");
    emitter.instruction("call __rt_mixed_from_value");                          // box the string-or-null half
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.cell));    // save boxed string cell
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.pair));     // reload pair row
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cell));    // reload boxed string cell
    emitter.instruction("mov QWORD PTR [r9 + 24], r10");                        // pair[0] = boxed string
    emitter.instruction("mov QWORD PTR [r9], 1");                               // publish pair length 1
    emitter.instruction("xor eax, eax");                                        // runtime value tag 0 = integer
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.piece_abs)); // absolute offset payload
    emitter.instruction("xor esi, esi");                                        // integer high word
    emitter.instruction("call __rt_mixed_from_value");                          // box the offset integer
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.pair));     // reload pair row
    emitter.instruction("mov QWORD PTR [r9 + 32], rax");                        // pair[1] = boxed offset
    emitter.instruction("mov QWORD PTR [r9], 2");                               // publish pair length 2
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.row));     // row array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.pair));    // raw pair row pointer
    emitter.instruction("call __rt_array_push_refcounted");                     // retain and append the pair (stamps value_type 4)
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.row));     // save possibly-grown row
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.pair));    // reload pair row
    emitter.instruction("call __rt_decref_array");                              // drop the helper-owned reference after the row retained it
    emitter.label("__rt_ma_cap_g_next_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.g_idx));    // reload group index
    emitter.instruction("add r9, 1");                                           // next group
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.g_idx));    // save group index
    emitter.instruction("jmp __rt_ma_cap_g_loop_linux_x86_64");                 // continue filling groups
    emitter.label("__rt_ma_cap_g_done_linux_x86_64");

    // -- SET_ORDER: box this match's row and push it into the outer array --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.php_flags)); // reload PHP flags
    emitter.instruction(&format!("test r9, {}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("jz __rt_ma_cap_advance_linux_x86_64");                 // PATTERN_ORDER rows live in the outer array already
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.outer));   // outer array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", st.row));     // raw row pointer
    emitter.instruction("call __rt_array_push_refcounted");                     // retain and append the row (stamps value_type 4)
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.outer));   // save possibly-grown outer array
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", st.row));     // reload row pointer
    emitter.instruction("call __rt_decref_array");                              // drop the helper-owned reference after the array retained it
    emitter.label("__rt_ma_cap_advance_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch slot 0 base
    emitter.instruction(&load_rm_so_slot0);                                     // r14 = rm_so of the full match
    emitter.instruction(&load_rm_eo_slot0);                                     // r11 = rm_eo of the full match
    emitter.instruction("cmp r11, r14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("jne __rt_ma_cap_pass2_nonempty_linux_x86_64");         // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // current cursor
    emitter.instruction("add r10, r11");                                        // empty-match end position = cursor + rm_eo
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // cursor moves to the match end
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", st.subject_ptr)); // retry offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.subject_len)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the retry position
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction("mov rsi, r10");                                        // retry at the match end position
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", st.nmatch));  // request all capture slots
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // regmatch vector
    emitter.instruction("mov r9, 0x80000008");                                  // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len"); // retry anchored non-empty at the match end
    emitter.instruction("test eax, eax");                                       // non-empty match at the same offset?
    emitter.instruction("jz __rt_ma_cap_pass2_record_linux_x86_64");            // record the retry match and advance past it
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // reload the cursor (the retry call clobbered r10)
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", st.subject_ptr)); // retry offset relative to the subject
    emitter.instruction(&format!("cmp r9, QWORD PTR [rsp + {}]", st.subject_len)); // already at the subject end?
    emitter.instruction("jge __rt_ma_cap_pass2_done_linux_x86_64");             // empty match at the end terminates the loop
    emitter.instruction("add r10, 1");                                          // advance one byte past the empty match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // save advanced cursor
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.i_idx));    // reload match index
    emitter.instruction("add r9, 1");                                           // next match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.i_idx));    // save match index
    emitter.instruction("jmp __rt_ma_cap_pass2_loop_linux_x86_64");             // continue pass 2
    emitter.label("__rt_ma_cap_pass2_nonempty_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.cur_pos)); // reload cursor
    emitter.instruction("add r10, r11");                                        // advance to rm_eo
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", st.cur_pos)); // save advanced cursor
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", st.i_idx));    // reload match index
    emitter.instruction("add r9, 1");                                           // next match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", st.i_idx));    // save match index
    emitter.instruction("jmp __rt_ma_cap_pass2_loop_linux_x86_64");             // continue pass 2
    emitter.label("__rt_ma_cap_pass2_done_linux_x86_64");

    emitter.label("__rt_ma_cap_build_done_linux_x86_64");
    emitter.instruction("lea rdi, [rsp]");                                      // reload compiled regex_t storage
    emitter.bl_c("pcre2_regfree"); // release compiled PCRE2 regex resources
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // reload regmatch vector
    emitter.instruction("test rdi, rdi");                                       // was a regmatch vector allocated?
    emitter.instruction("jz __rt_ma_cap_regmatches_freed_linux_x86_64");        // skip free when absent
    emitter.bl_c("free"); // release the regmatch_t vector
    emitter.label("__rt_ma_cap_regmatches_freed_linux_x86_64");
    emitter.instruction("jmp __rt_ma_cap_box_count_linux_x86_64");              // box the match count; the trampoline reloads the matrix into rdx

    emitter.label("__rt_ma_cap_box_count_linux_x86_64");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.match_count)); // int payload = match count

    emitter.instruction("xor eax, eax");                                        // tag 0 = int

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box the count as a Mixed cell

    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.outer));   // return the outer matrix array
    emitter.instruction("jmp __rt_ma_cap_ret_linux_x86_64");                    // share the common epilogue

    emitter.label("__rt_ma_cap_box_false_linux_x86_64");
    emitter.instruction("mov eax, 3");                                          // tag 3 = bool

    emitter.instruction("xor edi, edi");                                        // false payload

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box false as a Mixed cell

    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", st.outer));   // return the matrix array

    emitter.instruction("jmp __rt_ma_cap_ret_linux_x86_64");                    // share the common epilogue


    emitter.label("__rt_ma_cap_cleanup_fail_linux_x86_64");
    emitter.instruction("lea rdi, [rsp]");                                      // reload compiled regex_t storage
    emitter.bl_c("pcre2_regfree"); // release compiled PCRE2 regex resources before the empty result
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", st.regmatches_ptr)); // reload regmatch vector
    emitter.instruction("test rdi, rdi");                                       // was a regmatch vector allocated?
    emitter.instruction("jz __rt_ma_cap_cf_regmatches_freed_linux_x86_64");     // skip free when absent
    emitter.bl_c("free"); // release the regmatch_t vector
    emitter.label("__rt_ma_cap_cf_regmatches_freed_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", st.row_ptrs)); // reload row pointer vector
    emitter.instruction("test r10, r10");                                       // was a row vector allocated?
    emitter.instruction("jz __rt_ma_cap_fail_linux_x86_64");                    // skip free when absent
    emitter.instruction("mov rdi, r10");                                        // row pointer vector
    emitter.bl_c("free"); // release the row pointer vector
    emitter.label("__rt_ma_cap_fail_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", st.match_count)); // zero matches on failure
    emitter.instruction("mov edi, 0");                                          // empty array capacity
    emitter.instruction("mov esi, 16");                                         // plain string slots for the empty fallback
    emitter.instruction("call __rt_array_new");                                 // allocate the empty matrix
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", st.outer));   // save empty outer array
    emitter.instruction("jmp __rt_ma_cap_box_false_linux_x86_64");              // failure → boxed false + empty matrix

    emitter.label("__rt_ma_cap_ret_linux_x86_64");
    emitter.instruction(&format!("add rsp, {}", st.stack_size));                // release local scratch storage
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return count in rax and matrix pointer in rdx
}
/// ARM64 implementation of `__rt_preg_match_all_capture`.
/// Uses the AArch64 calling convention: pattern ptr/len in x1/x2, subject ptr/len in x3/x4,
/// PHP flags in x5, start offset in x6. Returns the match count in x0 and the outer matrix
/// array pointer in x1.
fn emit_preg_match_all_capture_arm64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_size = emitter.platform.regmatch_t_size();
    let re_nsub_off = emitter.platform.regex_re_nsub_offset();
    let rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let st = CapStack::new(regex_t_size);
    let save_off = st.stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_all_capture ---");
    emitter.label_global("__rt_preg_match_all_capture");

    emitter.instruction(&format!("sub sp, sp, #{}", st.stack_size));            // allocate the capture-matrix stack frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // set new frame pointer
    emitter.instruction(&format!("str x3, [sp, #{}]", st.subject_ptr));         // preserve subject ptr
    emitter.instruction(&format!("str x4, [sp, #{}]", st.subject_len));         // preserve subject len
    emitter.instruction(&format!("str x5, [sp, #{}]", st.php_flags));           // preserve PHP PREG flags
    emitter.instruction(&format!("str x6, [sp, #{}]", st.offset_arg));          // preserve start offset
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.regmatches_ptr));     // regmatch vector starts unallocated
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.row_ptrs));           // row pointer vector starts unallocated
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.outer));              // outer matrix starts empty
    emitter.instruction("bl __rt_preg_strip");                                  // strip delimiters: x1=stripped ptr, x2=len, x3=PCRE2 flags
    emitter.instruction(&format!("str x1, [sp, #{}]", st.stripped_ptr));        // preserve stripped pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", st.stripped_len));        // preserve stripped pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", st.pcre2_flags));         // preserve PCRE2 compile flags
    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("mov x0, sp");                                          // regex_t at sp
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.stripped_ptr));        // stripped pattern ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.stripped_len));        // stripped pattern len
    emitter.instruction(&format!("ldr x3, [sp, #{}]", st.pcre2_flags));         // PCRE2 compile flags
    emitter.bl_c("pcre2_regcomp_len"); // compile regex through PCRE2
    emitter.instruction("cbnz x0, __rt_ma_cap_fail_arm64");                     // compile failure maps to zero matches and an empty matrix
    emitter.instruction(&format!("ldr x9, [sp, #{}]", re_nsub_off));            // load regex_t.re_nsub
    emitter.instruction("add x9, x9, #1");                                      // include the full-match slot in the regmatch count
    emitter.instruction(&format!("str x9, [sp, #{}]", st.nmatch));              // save dynamic regmatch count
    emitter.instruction("mov x0, x9");                                          // copy nmatch before scaling to a malloc byte count
    if regmatch_size == 16 {
        emitter.instruction("lsl x0, x0, #4");                                  // malloc bytes = nmatch * 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x0, x0, #3");                                  // malloc bytes = nmatch * 8-byte regmatch_t slots
    }
    emitter.bl_c("malloc"); // allocate the regmatch_t vector for all capture groups
    emitter.instruction("cbz x0, __rt_ma_cap_cleanup_fail_arm64");              // allocation failure frees regex_t and returns empty
    emitter.instruction(&format!("str x0, [sp, #{}]", st.regmatches_ptr));      // save regmatch vector pointer

                                                                                // -- resolve the start offset (negative offsets count from the subject end, clamped to zero) --

    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.offset_arg));          // load requested start offset
    emitter.instruction("cmp x9, #0");                                          // is the offset negative?
    emitter.instruction("b.ge __rt_ma_cap_off_nonneg_arm64");                   // non-negative offsets skip the from-end adjustment
    emitter.instruction("mov x10, #-9223372036854775808");                      // load PHP_INT_MIN

    emitter.instruction("cmp x9, x10");                                         // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("b.eq __rt_ma_cap_off_min_arm64");                      // branch to the ValueError throw path

    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_len));        // subject length for from-end offsets
    emitter.instruction("add x9, x9, x10");                                     // negative offset counts from the subject end
    emitter.instruction("cmp x9, #0");                                          // still negative after adjustment?
    emitter.instruction("b.ge __rt_ma_cap_off_nonneg_arm64");                   // keep the adjusted offset
    emitter.instruction("mov x9, #0");                                          // clamp offsets before the subject start to zero
    emitter.label("__rt_ma_cap_off_nonneg_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_len));        // reload subject length
    emitter.instruction("cmp x9, x10");                                         // does the offset exceed the subject length?
    emitter.instruction("b.gt __rt_ma_cap_off_overflow_arm64");                 // positive overflow returns false + PREG_INTERNAL_ERROR

    emitter.label("__rt_ma_cap_off_ok_arm64");
    emitter.instruction(&format!("str x9, [sp, #{}]", st.start_rel));           // save start offset relative to subject begin
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_ptr));        // load subject base pointer
    emitter.instruction("add x10, x10, x9");                                    // start cursor = subject base + offset
    emitter.instruction(&format!("str x10, [sp, #{}]", st.start_ptr));          // save absolute start cursor
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_len));        // reload subject length
    emitter.instruction("sub x10, x10, x9");                                    // remaining bytes after the start offset
    emitter.instruction(&format!("str x10, [sp, #{}]", st.remaining));          // save remaining length
    emitter.instruction("b __rt_ma_cap_off_done_arm64");                        // skip the offset error paths

    emitter.label("__rt_ma_cap_off_overflow_arm64");
    emitter.instruction("mov x0, #1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("bl elephc_pcre2_set_last_error");                      // record the overflow for preg_last_error()

    emitter.instruction("b __rt_ma_cap_fail_arm64");                            // positive overflow → false + empty matrix

    emitter.label("__rt_ma_cap_off_min_arm64");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address before throwing

    emitter.instruction(&format!("add sp, sp, #{}", st.stack_size));            // release the frame before the ValueError throw

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_all_offset_min_msg",
        81,
    );
    emitter.label("__rt_ma_cap_off_done_arm64");

    // -- pass 1: count non-overlapping matches --
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.match_count));        // match count = 0
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.start_ptr));           // cursor starts at the resolved start
    emitter.instruction(&format!("str x9, [sp, #{}]", st.cur_pos));             // save current cursor
    emitter.label("__rt_ma_cap_count_loop_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_ptr));        // subject base
    emitter.instruction("sub x9, x9, x10");                                     // cursor offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.subject_len));         // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the cursor
    emitter.instruction("mov x0, sp");                                          // regex_t storage
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction("mov x3, #1");                                          // nmatch = 1, only the overall extent is needed
    emitter.instruction(&format!("ldr x4, [sp, #{}]", st.regmatches_ptr));      // regmatch buffer
    emitter.instruction("mov x5, #0");                                          // eflags = 0
    emitter.bl_c("pcre2_regexec_len"); // execute at the current cursor
    emitter.instruction("cbnz x0, __rt_ma_cap_count_done_arm64");               // no more matches
    emitter.label("__rt_ma_cap_count_record_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.match_count));         // reload count
    emitter.instruction("add x9, x9, #1");                                      // increment
    emitter.instruction(&format!("str x9, [sp, #{}]", st.match_count));         // save count
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.regmatches_ptr));     // regmatch slot 0 base
    emitter.instruction(&emitter.platform.regoff_load_instr("x14", "x10", 0));  // x14 = rm_so of the full match
    emitter.instruction(&emitter.platform.regoff_load_instr("x11", "x10", rm_eo_off)); // x11 = rm_eo of the full match
    emitter.instruction("cmp x11, x14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("b.ne __rt_ma_cap_count_nonempty_arm64");               // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // current cursor
    emitter.instruction("add x10, x10, x11");                                   // empty-match end position = cursor + rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // cursor moves to the match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", st.subject_ptr));         // subject base
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.subject_len));         // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the retry position
    emitter.instruction("mov x0, sp");                                          // regex_t storage
    emitter.instruction("mov x1, x10");                                         // retry at the match end position
    emitter.instruction("mov x3, #1");                                          // nmatch = 1
    emitter.instruction(&format!("ldr x4, [sp, #{}]", st.regmatches_ptr));      // regmatch buffer
    emitter.instruction("mov x5, #0x80000008");                                 // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len"); // retry anchored non-empty at the match end
    emitter.instruction("cbz x0, __rt_ma_cap_count_record_arm64");              // record the retry match and advance past it
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload the cursor (the retry call clobbered x10)
    emitter.instruction(&format!("ldr x7, [sp, #{}]", st.subject_ptr));         // reload the subject base (the retry call clobbered x7)
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_len));        // subject length
    emitter.instruction("cmp x9, x10");                                         // already at the subject end?
    emitter.instruction("b.ge __rt_ma_cap_count_done_arm64");                   // empty match at the end terminates the loop
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload cursor
    emitter.instruction("add x10, x10, #1");                                    // advance one byte past the empty match
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // save advanced cursor
    emitter.instruction("b __rt_ma_cap_count_loop_arm64");                      // continue counting
    emitter.label("__rt_ma_cap_count_nonempty_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload cursor
    emitter.instruction("add x10, x10, x11");                                   // advance to rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // save advanced cursor
    emitter.instruction("b __rt_ma_cap_count_loop_arm64");                      // continue counting
    emitter.label("__rt_ma_cap_count_done_arm64");

    // -- skip matrix construction for count-only callers --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction("mov x10, #1");                                         // materialize the internal count-only bit
    emitter.instruction("lsl x10, x10, #29");                                   // SKIP_MATRIX = 1 << 29
    emitter.instruction("tst x9, x10");                                         // count-only internal bit set?
    emitter.instruction("b.ne __rt_ma_cap_build_done_arm64");                   // skip the matrix build

    // -- allocate the outer matrix array of boxed rows --
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.match_count));        // match count
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_SET_ORDER));               // SET_ORDER or PATTERN_ORDER?
    emitter.instruction("b.ne __rt_ma_cap_outer_set_arm64");                    // SET_ORDER sizes the outer array by match count
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.nmatch));              // PATTERN_ORDER sizes by capture-group count
    emitter.instruction("b __rt_ma_cap_outer_alloc_arm64");                     // b __rt_ma_cap_outer_alloc_arm64
    emitter.label("__rt_ma_cap_outer_set_arm64");
    emitter.instruction("mov x0, x10");                                         // SET_ORDER outer capacity = match count
    emitter.label("__rt_ma_cap_outer_alloc_arm64");
    emitter.instruction("mov x1, #8");                                          // outer rows are raw nested-array pointers (value_type 4)
    emitter.instruction("bl __rt_array_new");                                   // allocate the outer matrix array
    emitter.instruction(&format!("str x0, [sp, #{}]", st.outer));               // save outer array pointer

    // -- PATTERN_ORDER: pre-create one row array per capture group and push it into the outer array --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_SET_ORDER));               // is SET_ORDER set?
    emitter.instruction("b.ne __rt_ma_cap_pass2_arm64");                        // SET_ORDER rows are created per match in pass 2
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.nmatch));              // row count = capture-group count
    emitter.instruction("lsl x0, x0, #3");                                      // row pointer vector bytes
    emitter.bl_c("malloc"); // allocate the per-group row pointer vector
    emitter.instruction("cbz x0, __rt_ma_cap_cleanup_fail_arm64");              // allocation failure frees everything
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row_ptrs));            // save row pointer vector
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.g_idx));              // group index = 0
    emitter.label("__rt_ma_cap_prow_loop_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.nmatch));             // capture-group count
    emitter.instruction("cmp x9, x10");                                         // all groups handled?
    emitter.instruction("b.ge __rt_ma_cap_prow_done_arm64");                    // done creating rows
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.match_count));         // row capacity = match count
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_OFFSET_CAPTURE));          // offset capture needs boxed rows?
    emitter.instruction("b.ne __rt_ma_cap_prow_boxed_arm64");                   // boxed row slots
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // null capture needs boxed rows?
    emitter.instruction("b.ne __rt_ma_cap_prow_boxed_arm64");                   // boxed row slots
    emitter.instruction("mov x1, #16");                                         // plain rows store ptr/len string slots
    emitter.instruction("b __rt_ma_cap_prow_alloc_arm64");                      // b __rt_ma_cap_prow_alloc_arm64
    emitter.label("__rt_ma_cap_prow_boxed_arm64");
    emitter.instruction("mov x1, #8");                                          // boxed rows store Mixed cell pointers
    emitter.label("__rt_ma_cap_prow_alloc_arm64");
    emitter.instruction("bl __rt_array_new");                                   // allocate this group's row array (element stamps come from the push helpers)
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row));                 // save row pointer
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.row_ptrs));           // row pointer vector base
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction("lsl x9, x9, #3");                                      // scale index to pointer slots
    emitter.instruction("add x10, x10, x9");                                    // address this group's row pointer slot
    emitter.instruction(&format!("ldr x11, [sp, #{}]", st.row));                // reload row pointer
    emitter.instruction("str x11, [x10]");                                      // row_ptrs[g] = row
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.outer));               // outer array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.row));                 // raw row pointer
    emitter.instruction("bl __rt_array_push_refcounted");                       // retain and append the row (stamps value_type 4)
    emitter.instruction(&format!("str x0, [sp, #{}]", st.outer));               // save possibly-grown outer array
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.row));                 // reload row pointer
    emitter.instruction("bl __rt_decref_array");                                // drop the helper-owned reference after the array retained it
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction("add x9, x9, #1");                                      // next group
    emitter.instruction(&format!("str x9, [sp, #{}]", st.g_idx));               // save group index
    emitter.instruction("b __rt_ma_cap_prow_loop_arm64");                       // continue creating rows
    emitter.label("__rt_ma_cap_prow_done_arm64");

    // -- pass 2: refill the matrix row by row --
    emitter.label("__rt_ma_cap_pass2_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.start_ptr));           // reset cursor to the start
    emitter.instruction(&format!("str x9, [sp, #{}]", st.cur_pos));             // save cursor
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.subject_len));         // reload subject length
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.start_rel));          // start offset
    emitter.instruction("sub x9, x9, x10");                                     // remaining = len - start offset
    emitter.instruction(&format!("str x9, [sp, #{}]", st.remaining));           // save remaining
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.i_idx));              // match index = 0
    emitter.label("__rt_ma_cap_pass2_loop_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_ptr));        // subject base
    emitter.instruction("sub x9, x9, x10");                                     // cursor offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.subject_len));         // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the cursor
    emitter.instruction("mov x0, sp");                                          // regex_t storage
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction(&format!("ldr x3, [sp, #{}]", st.nmatch));              // request all capture slots
    emitter.instruction(&format!("ldr x4, [sp, #{}]", st.regmatches_ptr));      // regmatch vector
    emitter.instruction("mov x5, #0");                                          // eflags = 0
    emitter.bl_c("pcre2_regexec_len"); // execute at the current cursor
    emitter.instruction("cbnz x0, __rt_ma_cap_pass2_done_arm64");               // no more matches
    emitter.label("__rt_ma_cap_pass2_record_arm64");

    // -- SET_ORDER: create this match's row before filling its groups --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("b.eq __rt_ma_cap_srow_done_arm64");                    // PATTERN_ORDER rows already exist
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.nmatch));              // row capacity = capture-group count
    emitter.instruction(&format!("tst x9, #{}", PREG_OFFSET_CAPTURE));          // boxed row?
    emitter.instruction("b.ne __rt_ma_cap_srow_boxed_arm64");                   // boxed row slots
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // boxed row?
    emitter.instruction("b.ne __rt_ma_cap_srow_boxed_arm64");                   // boxed row slots
    emitter.instruction("mov x1, #16");                                         // plain ptr/len string slots
    emitter.instruction("b __rt_ma_cap_srow_alloc_arm64");                      // b __rt_ma_cap_srow_alloc_arm64
    emitter.label("__rt_ma_cap_srow_boxed_arm64");
    emitter.instruction("mov x1, #8");                                          // boxed Mixed cell slots
    emitter.label("__rt_ma_cap_srow_alloc_arm64");
    emitter.instruction("bl __rt_array_new");                                   // allocate this match's row (element stamps come from the push helpers)
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row));                 // save this match's row
    emitter.label("__rt_ma_cap_srow_done_arm64");

    // -- fill every capture group of this match into the current row --
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.g_idx));              // group index = 0
    emitter.label("__rt_ma_cap_g_loop_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.nmatch));             // capture-group count
    emitter.instruction("cmp x9, x10");                                         // all groups filled?
    emitter.instruction("b.ge __rt_ma_cap_g_done_arm64");                       // done with this match
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("b.ne __rt_ma_cap_g_row_set_arm64");                    // row already current
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.row_ptrs));           // row pointer vector base
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction("lsl x9, x9, #3");                                      // scale index to pointer slots
    emitter.instruction("add x10, x10, x9");                                    // address this group's row pointer
    emitter.instruction("ldr x10, [x10]");                                      // row = row_ptrs[g]
    emitter.instruction(&format!("str x10, [sp, #{}]", st.row));                // save current row
    emitter.label("__rt_ma_cap_g_row_set_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.regmatches_ptr));     // regmatch vector base
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    if regmatch_size == 16 {
        emitter.instruction("lsl x9, x9, #4");                                  // scale index by 16-byte regmatch_t stride
    } else {
        emitter.instruction("lsl x9, x9, #3");                                  // scale index by 8-byte regmatch_t stride
    }
    emitter.instruction("add x10, x10, x9");                                    // x10 = &regmatch[g]
    emitter.instruction(&emitter.platform.regoff_load_instr("x14", "x10", 0));  // x14 = rm_so
    emitter.instruction(&emitter.platform.regoff_load_instr("x15", "x10", rm_eo_off)); // x15 = rm_eo
    emitter.instruction("cmp x14, #0");                                         // unmatched capture groups have negative rm_so
    emitter.instruction("b.ge __rt_ma_cap_matched_arm64");                      // handle matched group
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.start_ptr));           // empty piece points at subject start
    emitter.instruction(&format!("str x9, [sp, #{}]", st.piece_ptr));           // save empty piece ptr
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.piece_len));          // empty piece length
    emitter.instruction("mov x9, #-1");                                         // unmatched offset sentinel -1
    emitter.instruction(&format!("str x9, [sp, #{}]", st.piece_abs));           // save absolute offset
    emitter.instruction("mov x9, #1");                                          // unmatched flag
    emitter.instruction(&format!("str x9, [sp, #{}]", st.unmatched));           // save unmatched flag
    emitter.instruction("b __rt_ma_cap_fill_arm64");                            // store the capture value
    emitter.label("__rt_ma_cap_matched_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction("add x9, x9, x14");                                     // piece ptr = cursor + rm_so
    emitter.instruction(&format!("str x9, [sp, #{}]", st.piece_ptr));           // save piece ptr
    emitter.instruction("sub x9, x15, x14");                                    // piece len = rm_eo - rm_so
    emitter.instruction(&format!("str x9, [sp, #{}]", st.piece_len));           // save piece len
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.cur_pos));             // current cursor
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.start_ptr));          // resolved start cursor
    emitter.instruction("sub x9, x9, x10");                                     // bytes consumed since the start
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.start_rel));          // start offset relative to subject
    emitter.instruction("add x9, x9, x10");                                     // plus the start offset
    emitter.instruction("add x9, x9, x14");                                     // absolute piece offset from the subject begin
    emitter.instruction(&format!("str x9, [sp, #{}]", st.piece_abs));           // save absolute offset
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.unmatched));          // matched flag = 0
    emitter.label("__rt_ma_cap_fill_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_OFFSET_CAPTURE));          // offset capture requested?
    emitter.instruction("b.ne __rt_ma_cap_fill_pair_arm64");                    // build a [string, offset] pair row
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // boxed row mode?
    emitter.instruction("b.ne __rt_ma_cap_fill_boxed_arm64");                   // box the value as a Mixed cell
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.row));                 // row array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.piece_ptr));           // piece ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.piece_len));           // piece len
    emitter.instruction("bl __rt_array_push_str");                              // append the plain string capture
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row));                 // save possibly-grown row
    emitter.instruction("b __rt_ma_cap_g_next_arm64");                          // next group
    emitter.label("__rt_ma_cap_fill_boxed_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.unmatched));           // unmatched flag
    emitter.instruction("cbnz x9, __rt_ma_cap_fb_null_arm64");                  // box null instead of empty string
    emitter.instruction("mov x0, #1");                                          // runtime value tag 1 = string
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.piece_ptr));           // string payload ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.piece_len));           // string payload len
    emitter.instruction("b __rt_ma_cap_fb_box_arm64");                          // b __rt_ma_cap_fb_box_arm64
    emitter.label("__rt_ma_cap_fb_null_arm64");
    emitter.instruction("mov x0, #8");                                          // runtime value tag 8 = null
    emitter.instruction("mov x1, #0");                                          // null has no payload
    emitter.instruction("mov x2, #0");                                          // null has no high word
    emitter.label("__rt_ma_cap_fb_box_arm64");
    emitter.instruction("bl __rt_mixed_from_value");                            // box the capture value as a Mixed cell
    emitter.instruction(&format!("str x0, [sp, #{}]", st.cell));                // save boxed cell
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.row));                 // row array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.cell));                // boxed cell
    emitter.instruction("bl __rt_array_push_refcounted");                       // append the boxed cell to the row
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row));                 // save possibly-grown row
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.cell));                // reload boxed cell
    emitter.instruction("bl __rt_decref_mixed");                                // drop the helper-owned reference
    emitter.instruction("b __rt_ma_cap_g_next_arm64");                          // next group
    emitter.label("__rt_ma_cap_fill_pair_arm64");
    emitter.instruction("mov x0, #2");                                          // pair row capacity 2
    emitter.instruction("mov x1, #8");                                          // pair row stores boxed cells
    emitter.instruction("bl __rt_array_new");                                   // allocate the [string, offset] pair row
    emit_stamp_mixed_arm64(emitter, "x0"); // stamp boxed-Mixed slots
    emitter.instruction(&format!("str x0, [sp, #{}]", st.pair));                // save pair row pointer
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.unmatched));           // unmatched flag
    emitter.instruction("cbnz x9, __rt_ma_cap_fp_null_arm64");                  // store null as the string half
    emitter.instruction("mov x0, #1");                                          // runtime value tag 1 = string
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.piece_ptr));           // string payload ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.piece_len));           // string payload len
    emitter.instruction("b __rt_ma_cap_fp_box_arm64");                          // box the string piece as Mixed
    emitter.label("__rt_ma_cap_fp_null_arm64");
    emitter.instruction("mov x0, #8");                                          // runtime value tag 8 = null
    emitter.instruction("mov x1, #0");                                          // null payload
    emitter.instruction("mov x2, #0");                                          // null high word
    emitter.label("__rt_ma_cap_fp_box_arm64");
    emitter.instruction("bl __rt_mixed_from_value");                            // box the string-or-null half
    emitter.instruction(&format!("str x0, [sp, #{}]", st.cell));                // save boxed string cell
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.pair));                // reload pair row
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cell));               // reload boxed string cell
    emitter.instruction("str x10, [x9, #24]");                                  // pair[0] = boxed string
    emitter.instruction("mov x10, #1");                                         // publish pair length 1
    emitter.instruction("str x10, [x9]");                                       // store pair length
    emitter.instruction("mov x0, #0");                                          // runtime value tag 0 = integer
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.piece_abs));           // absolute offset payload
    emitter.instruction("mov x2, #0");                                          // integer high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the offset integer
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.pair));                // reload pair row
    emitter.instruction("str x0, [x9, #32]");                                   // pair[1] = boxed offset
    emitter.instruction("mov x10, #2");                                         // publish pair length 2
    emitter.instruction("str x10, [x9]");                                       // store pair length
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.row));                 // row array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.pair));                // raw pair row pointer
    emitter.instruction("bl __rt_array_push_refcounted");                       // retain and append the pair (stamps value_type 4)
    emitter.instruction(&format!("str x0, [sp, #{}]", st.row));                 // save possibly-grown row
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.pair));                // reload pair row
    emitter.instruction("bl __rt_decref_array");                                // drop the helper-owned reference after the row retained it
    emitter.label("__rt_ma_cap_g_next_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.g_idx));               // reload group index
    emitter.instruction("add x9, x9, #1");                                      // next group
    emitter.instruction(&format!("str x9, [sp, #{}]", st.g_idx));               // save group index
    emitter.instruction("b __rt_ma_cap_g_loop_arm64");                          // continue filling groups
    emitter.label("__rt_ma_cap_g_done_arm64");

    // -- SET_ORDER: box this match's row and push it into the outer array --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.php_flags));           // reload PHP flags
    emitter.instruction(&format!("tst x9, #{}", PREG_SET_ORDER));               // SET_ORDER?
    emitter.instruction("b.eq __rt_ma_cap_advance_arm64");                      // PATTERN_ORDER rows live in the outer array already
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.outer));               // outer array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.row));                 // raw row pointer
    emitter.instruction("bl __rt_array_push_refcounted");                       // retain and append the row (stamps value_type 4)
    emitter.instruction(&format!("str x0, [sp, #{}]", st.outer));               // save possibly-grown outer array
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.row));                 // reload row pointer
    emitter.instruction("bl __rt_decref_array");                                // drop the helper-owned reference after the array retained it
    emitter.label("__rt_ma_cap_advance_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.regmatches_ptr));     // regmatch slot 0 base
    emitter.instruction(&emitter.platform.regoff_load_instr("x14", "x10", 0));  // x14 = rm_so of the full match
    emitter.instruction(&emitter.platform.regoff_load_instr("x11", "x10", rm_eo_off)); // x11 = rm_eo of the full match
    emitter.instruction("cmp x11, x14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("b.ne __rt_ma_cap_pass2_nonempty_arm64");               // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // current cursor
    emitter.instruction("add x10, x10, x11");                                   // empty-match end position = cursor + rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // cursor moves to the match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", st.subject_ptr));         // subject base
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", st.subject_len));         // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the retry position
    emitter.instruction("mov x0, sp");                                          // regex_t storage
    emitter.instruction("mov x1, x10");                                         // retry at the match end position
    emitter.instruction(&format!("ldr x3, [sp, #{}]", st.nmatch));              // request all capture slots
    emitter.instruction(&format!("ldr x4, [sp, #{}]", st.regmatches_ptr));      // regmatch vector
    emitter.instruction("mov x5, #0x80000008");                                 // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len"); // retry anchored non-empty at the match end
    emitter.instruction("cbz x0, __rt_ma_cap_pass2_record_arm64");              // record the retry match and advance past it
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload the cursor (the retry call clobbered x10)
    emitter.instruction(&format!("ldr x7, [sp, #{}]", st.subject_ptr));         // reload the subject base (the retry call clobbered x7)
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.subject_len));        // subject length
    emitter.instruction("cmp x9, x10");                                         // already at the subject end?
    emitter.instruction("b.ge __rt_ma_cap_pass2_done_arm64");                   // empty match at the end terminates the loop
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload cursor
    emitter.instruction("add x10, x10, #1");                                    // advance one byte past the empty match
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // save advanced cursor
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.i_idx));               // reload match index
    emitter.instruction("add x9, x9, #1");                                      // next match
    emitter.instruction(&format!("str x9, [sp, #{}]", st.i_idx));               // save match index
    emitter.instruction("b __rt_ma_cap_pass2_loop_arm64");                      // continue pass 2
    emitter.label("__rt_ma_cap_pass2_nonempty_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.cur_pos));            // reload cursor
    emitter.instruction("add x10, x10, x11");                                   // advance to rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", st.cur_pos));            // save advanced cursor
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st.i_idx));               // reload match index
    emitter.instruction("add x9, x9, #1");                                      // next match
    emitter.instruction(&format!("str x9, [sp, #{}]", st.i_idx));               // save match index
    emitter.instruction("b __rt_ma_cap_pass2_loop_arm64");                      // continue pass 2
    emitter.label("__rt_ma_cap_pass2_done_arm64");

    emitter.label("__rt_ma_cap_build_done_arm64");
    emitter.instruction("mov x0, sp");                                          // reload compiled regex_t storage
    emitter.bl_c("pcre2_regfree"); // release compiled PCRE2 regex resources
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.regmatches_ptr));      // reload regmatch vector
    emitter.instruction("cbz x0, __rt_ma_cap_regmatches_freed_arm64");          // skip free when absent
    emitter.instruction("bl free");                                             // release the regmatch_t vector
    emitter.label("__rt_ma_cap_regmatches_freed_arm64");
    emitter.instruction("b __rt_ma_cap_box_count_arm64");                       // box the match count; the trampoline reloads the matrix into x1

    emitter.label("__rt_ma_cap_box_count_arm64");
    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.match_count));         // int payload = match count

    emitter.instruction("mov x0, #0");                                          // tag 0 = int

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box the count as a Mixed cell

    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.outer));               // return the outer matrix array
    emitter.instruction("b __rt_ma_cap_ret_arm64");                             // share the common epilogue

    emitter.label("__rt_ma_cap_box_false_arm64");
    emitter.instruction("mov x0, #3");                                          // tag 3 = bool

    emitter.instruction("mov x1, #0");                                          // false payload

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box false as a Mixed cell

    emitter.instruction(&format!("ldr x1, [sp, #{}]", st.outer));               // return the matrix array

    emitter.instruction("b __rt_ma_cap_ret_arm64");                             // share the common epilogue


    emitter.label("__rt_ma_cap_cleanup_fail_arm64");
    emitter.instruction("mov x0, sp");                                          // reload compiled regex_t storage
    emitter.bl_c("pcre2_regfree"); // release compiled PCRE2 regex resources before the empty result
    emitter.instruction(&format!("ldr x0, [sp, #{}]", st.regmatches_ptr));      // reload regmatch vector
    emitter.instruction("cbz x0, __rt_ma_cap_cf_regmatches_freed_arm64");       // skip free when absent
    emitter.instruction("bl free");                                             // release the regmatch_t vector
    emitter.label("__rt_ma_cap_cf_regmatches_freed_arm64");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", st.row_ptrs));           // reload row pointer vector
    emitter.instruction("cbz x10, __rt_ma_cap_fail_arm64");                     // skip free when absent
    emitter.instruction("mov x0, x10");                                         // row pointer vector
    emitter.instruction("bl free");                                             // release the row pointer vector
    emitter.label("__rt_ma_cap_fail_arm64");
    emitter.instruction(&format!("str xzr, [sp, #{}]", st.match_count));        // zero matches on failure
    emitter.instruction("mov x0, #0");                                          // empty array capacity
    emitter.instruction("mov x1, #16");                                         // plain string slots for the empty fallback
    emitter.instruction("bl __rt_array_new");                                   // allocate the empty matrix
    emitter.instruction(&format!("str x0, [sp, #{}]", st.outer));               // save empty outer array
    emitter.instruction("b __rt_ma_cap_box_false_arm64");                       // failure → boxed false + empty matrix

    emitter.label("__rt_ma_cap_ret_arm64");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", st.stack_size));            // deallocate stack frame
    emitter.instruction("ret");                                                 // return count in x0 and matrix pointer in x1
}

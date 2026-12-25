//! Purpose:
//! Emits the `__rt_preg_strip`, `__rt_preg_strip_done` runtime helper assembly for preg strip.
//! Keeps PHP regex delimiter handling and PCRE2 POSIX-wrapper flag extraction in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Regex helpers preserve PHP PCRE-flavored pattern bytes and pass PCRE2 POSIX-wrapper flags downstream.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits the `__rt_preg_strip` runtime helper for stripping PHP regex delimiters.
///
/// Transforms PHP PCRE patterns by removing the leading/trailing delimiter and extracting
/// PCRE2 POSIX-wrapper flags. The opening delimiter is the first byte; any byte that is not
/// alphanumeric, ASCII whitespace, or a backslash is accepted (e.g. `/`, `#`, `~`, `!`, `%`).
/// The closing delimiter is the same byte, located by a reverse scan past trailing flag
/// letters, so `"#pattern#i"` becomes `("pattern", REG_ICASE)`.
///
/// Dispatches to `emit_preg_strip_linux_x86_64` on x86_64; ARM64 uses inline scalar
/// loads/stores in the main emitter. Undelimited or invalidly-delimited patterns (digit,
/// letter, whitespace, or backslash opener) are returned unchanged with flags=0. Bracket-pair
/// delimiters (`(){}[]<>`) are not yet supported and fall through as unchanged.
///
/// Input:  x1=pattern ptr, x2=pattern len
/// Output: x1=stripped pattern ptr, x2=stripped len, x3=PCRE2 POSIX cflags
pub(crate) fn emit_preg_strip(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_strip_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: preg_strip_delimiters ---");
    emitter.label_global("__rt_preg_strip");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #48");                                     // allocate 48 bytes
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set new frame pointer

    emitter.instruction("str x1, [sp, #0]");                                    // save pattern ptr
    emitter.instruction("str x2, [sp, #8]");                                    // save pattern len
    emitter.instruction("mov x3, #0");                                          // flags = 0
    emitter.instruction("str x3, [sp, #16]");                                   // save flags

    // -- read the opening delimiter and reject undelimited/invalid openers --
    emitter.instruction("cbz x2, __rt_preg_strip_done");                        // empty patterns have no delimiter to strip
    emitter.instruction("ldrb w13, [x1]");                                      // load the opening delimiter byte for later closing comparison
    emitter.instruction("cmp w13, #48");                                        // compare the delimiter with '0'
    emitter.instruction("b.lo __rt_preg_strip_not_digit");                      // bytes below '0' cannot be a decimal digit
    emitter.instruction("cmp w13, #57");                                        // compare the delimiter with '9'
    emitter.instruction("b.ls __rt_preg_strip_done");                           // a digit opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_digit");
    emitter.instruction("cmp w13, #65");                                        // compare the delimiter with 'A'
    emitter.instruction("b.lo __rt_preg_strip_not_upper");                      // bytes below 'A' are not uppercase letters
    emitter.instruction("cmp w13, #90");                                        // compare the delimiter with 'Z'
    emitter.instruction("b.ls __rt_preg_strip_done");                           // an uppercase-letter opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_upper");
    emitter.instruction("cmp w13, #97");                                        // compare the delimiter with 'a'
    emitter.instruction("b.lo __rt_preg_strip_not_lower");                      // bytes below 'a' are not lowercase letters
    emitter.instruction("cmp w13, #122");                                       // compare the delimiter with 'z'
    emitter.instruction("b.ls __rt_preg_strip_done");                           // a lowercase-letter opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_lower");
    emitter.instruction("cmp w13, #32");                                        // compare the delimiter with an ASCII space
    emitter.instruction("b.eq __rt_preg_strip_done");                           // a space delimiter is invalid, leave the pattern unchanged
    emitter.instruction("cmp w13, #92");                                        // compare the delimiter with a backslash
    emitter.instruction("b.eq __rt_preg_strip_done");                           // a backslash delimiter is invalid, leave the pattern unchanged
    emitter.instruction("cmp w13, #9");                                         // compare the delimiter with the tab control byte
    emitter.instruction("b.lo __rt_preg_strip_scan_start");                     // control bytes below tab are accepted delimiters
    emitter.instruction("cmp w13, #13");                                        // compare the delimiter with carriage return
    emitter.instruction("b.ls __rt_preg_strip_done");                           // tab..CR whitespace delimiters are invalid in PHP
    emitter.label("__rt_preg_strip_scan_start");

    // -- find the matching closing delimiter by scanning from the end --
    emitter.instruction("sub x10, x2, #1");                                     // start from last char
    emitter.label("__rt_preg_strip_scan");
    emitter.instruction("cmp x10, #1");                                         // must have at least 1 char between delimiters
    emitter.instruction("b.lt __rt_preg_strip_done");                           // no closing delimiter found
    emitter.instruction("ldrb w9, [x1, x10]");                                  // load byte at position
    emitter.instruction("cmp w9, w13");                                         // check for the closing delimiter matching the opener
    emitter.instruction("b.eq __rt_preg_strip_found");                          // found it

    // -- check supported PCRE2 POSIX-wrapper flags --
    emitter.instruction("ldr x3, [sp, #16]");                                   // load the accumulated PCRE2 POSIX compile flags
    emitter.instruction("cmp w9, #105");                                        // check for 'i' case-insensitive modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_m");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #1");                                      // add REG_ICASE for case-insensitive matching
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_m");
    emitter.instruction("cmp w9, #109");                                        // check for 'm' multiline modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_s");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #2");                                      // add REG_NEWLINE so PCRE2 treats anchors as multiline
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_s");
    emitter.instruction("cmp w9, #115");                                        // check for 's' dotall modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_u");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #16");                                     // add REG_DOTALL so '.' can match newlines
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_u");
    emitter.instruction("cmp w9, #117");                                        // check for 'u' UTF-8 modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_U");                         // try the next supported regex modifier
    emitter.instruction("mov x12, #1088");                                      // materialize REG_UTF | REG_UCP for Unicode-aware PCRE2 matching
    emitter.instruction("orr x3, x3, x12");                                     // add UTF and Unicode-property matching flags
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_U");
    emitter.instruction("cmp w9, #85");                                         // check for 'U' ungreedy modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_x");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #512");                                    // add REG_UNGREEDY for inverted quantifier greediness
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_x");
    emitter.instruction("cmp w9, #120");                                        // check for 'x' extended modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_A");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #4096");                                   // add the crate-private extended flag (0x1000)
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_A");
    emitter.instruction("cmp w9, #65");                                         // check for 'A' anchored modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_D");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #8192");                                   // add the crate-private anchored flag (0x2000)
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_D");
    emitter.instruction("cmp w9, #68");                                         // check for 'D' dollar-end-only modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_n");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #16384");                                  // add the crate-private dollar-end-only flag (0x4000)
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_n");
    emitter.instruction("cmp w9, #110");                                        // check for 'n' no-auto-capture modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_J");                         // try the next supported regex modifier
    emitter.instruction("orr x3, x3, #32768");                                  // add the crate-private no-auto-capture flag (0x8000)
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_J");
    emitter.instruction("cmp w9, #74");                                         // check for 'J' duplicate-names modifier
    emitter.instruction("b.ne __rt_preg_strip_flag_S");                         // try the next supported regex modifier
    emitter.instruction("mov x12, #65536");                                     // materialize the crate-private dup-names flag (0x10000)
    emitter.instruction("orr x3, x3, x12");                                     // add it to the accumulator
    emitter.instruction("b __rt_preg_strip_save_flag");                         // save the updated flag word
    emitter.label("__rt_preg_strip_flag_S");
    emitter.instruction("cmp w9, #83");                                         // 'S' study modifier: accepted, no behavioral change
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");                      // skip without setting a flag
    emitter.instruction("cmp w9, #88");                                         // 'X' extra modifier: accepted, no behavioral change
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");                      // skip without setting a flag
    emitter.instruction("cmp w9, #32");                                         // whitespace between modifiers is ignored
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");
    emitter.instruction("cmp w9, #9");                                          // tab
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");
    emitter.instruction("cmp w9, #10");                                         // line feed
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");
    emitter.instruction("cmp w9, #13");                                         // carriage return
    emitter.instruction("b.eq __rt_preg_strip_skip_flag");
    emitter.instruction("cmp w9, #101");                                        // 'e' modifier was removed in PHP 7: fail like php-src
    emitter.instruction("b.ne __rt_preg_strip_flag_unknown");
    emitter.instruction("mov x12, #131072");                                    // crate-private removed-/e flag (0x20000)
    emitter.instruction("orr x3, x3, x12");
    emitter.instruction("b __rt_preg_strip_save_flag");
    emitter.label("__rt_preg_strip_flag_unknown");
    emitter.instruction("mov x12, #262144");                                    // unknown modifier: crate-private failure flag (0x40000)
    emitter.instruction("orr x3, x3, x12");
    emitter.label("__rt_preg_strip_save_flag");
    emitter.instruction("str x3, [sp, #16]");                                   // save accumulated PCRE2 POSIX flags
    emitter.label("__rt_preg_strip_skip_flag");
    emitter.instruction("sub x10, x10, #1");                                    // move backward
    emitter.instruction("b __rt_preg_strip_scan");                              // continue scanning

    // -- found closing delimiter at x10 --
    emitter.label("__rt_preg_strip_found");
    emitter.instruction("add x1, x1, #1");                                      // skip opening delimiter
    emitter.instruction("sub x2, x10, #1");                                     // length = closing_pos - 1

    emitter.label("__rt_preg_strip_done");
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload flags

    // -- tear down and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return
}

/// x86_64-specific emitter for `__rt_preg_strip`.
///
/// Uses System V AMD64 ABI: pattern pointer in `rax`, length in `rdx`; returns stripped
/// pattern pointer in `rax`, stripped length in `rdx`, and PCRE2 POSIX cflags in `rcx`.
/// Clobbers `r8`, `r9` as temporaries during the reverse scan and holds the opening delimiter
/// byte in `r10`. Returns patterns unchanged when the opener is alphanumeric, whitespace, or a
/// backslash (undelimited or invalidly-delimited raw regex payloads).
fn emit_preg_strip_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_strip_delimiters ---");
    emitter.label_global("__rt_preg_strip");

    emitter.instruction("xor ecx, ecx");                                        // clear the regex flag accumulator so undelimited patterns default to no modifiers
    emitter.instruction("test rdx, rdx");                                       // skip delimiter stripping when the pattern string is empty
    emitter.instruction("jz __rt_preg_strip_done_linux_x86_64");                // empty patterns already behave like raw undelimited regex payloads
    emitter.instruction("movzx r10d, BYTE PTR [rax]");                          // load the opening delimiter byte for validation and later closing comparison
    emitter.instruction("cmp r10d, 48");                                        // compare the delimiter with '0'
    emitter.instruction("jl __rt_preg_strip_not_digit_linux_x86_64");           // bytes below '0' cannot be a decimal digit
    emitter.instruction("cmp r10d, 57");                                        // compare the delimiter with '9'
    emitter.instruction("jle __rt_preg_strip_done_linux_x86_64");               // a digit opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_digit_linux_x86_64");
    emitter.instruction("cmp r10d, 65");                                        // compare the delimiter with 'A'
    emitter.instruction("jl __rt_preg_strip_not_upper_linux_x86_64");           // bytes below 'A' are not uppercase letters
    emitter.instruction("cmp r10d, 90");                                        // compare the delimiter with 'Z'
    emitter.instruction("jle __rt_preg_strip_done_linux_x86_64");               // an uppercase-letter opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_upper_linux_x86_64");
    emitter.instruction("cmp r10d, 97");                                        // compare the delimiter with 'a'
    emitter.instruction("jl __rt_preg_strip_not_lower_linux_x86_64");           // bytes below 'a' are not lowercase letters
    emitter.instruction("cmp r10d, 122");                                       // compare the delimiter with 'z'
    emitter.instruction("jle __rt_preg_strip_done_linux_x86_64");               // a lowercase-letter opener means an undelimited pattern
    emitter.label("__rt_preg_strip_not_lower_linux_x86_64");
    emitter.instruction("cmp r10d, 32");                                        // compare the delimiter with an ASCII space
    emitter.instruction("je __rt_preg_strip_done_linux_x86_64");                // a space delimiter is invalid, leave the pattern unchanged
    emitter.instruction("cmp r10d, 92");                                        // compare the delimiter with a backslash
    emitter.instruction("je __rt_preg_strip_done_linux_x86_64");                // a backslash delimiter is invalid, leave the pattern unchanged
    emitter.instruction("cmp r10d, 9");                                         // compare the delimiter with the tab control byte
    emitter.instruction("jl __rt_preg_strip_scan_start_linux_x86_64");          // control bytes below tab are accepted delimiters
    emitter.instruction("cmp r10d, 13");                                        // compare the delimiter with carriage return
    emitter.instruction("jle __rt_preg_strip_done_linux_x86_64");               // tab..CR whitespace delimiters are invalid in PHP
    emitter.label("__rt_preg_strip_scan_start_linux_x86_64");
    emitter.instruction("mov r9, rdx");                                         // seed the reverse scan cursor from the full source pattern length
    emitter.instruction("sub r9, 1");                                           // start scanning from the final byte looking for flags or the closing delimiter

    emitter.label("__rt_preg_strip_scan_linux_x86_64");
    emitter.instruction("cmp r9, 1");                                           // stop when there is no room left for a distinct closing delimiter
    emitter.instruction("jl __rt_preg_strip_done_linux_x86_64");                // malformed slash patterns fall back to the original undelimited payload
    emitter.instruction("movzx r8d, BYTE PTR [rax + r9]");                      // load the current reverse-scan byte from the delimited pattern literal
    emitter.instruction("cmp r8d, r10d");                                       // did the reverse scan find the closing delimiter matching the opener?
    emitter.instruction("je __rt_preg_strip_found_linux_x86_64");               // stop once the closing delimiter is located
    emitter.instruction("cmp r8d, 105");                                        // detect the trailing 'i' case-insensitive modifier while walking backward
    emitter.instruction("jne __rt_preg_strip_flag_m_linux_x86_64");             // try the next supported regex modifier
    emitter.instruction("or rcx, 1");                                           // record REG_ICASE for PCRE2 POSIX compilation
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");          // continue scanning toward the opening delimiter
    emitter.label("__rt_preg_strip_flag_m_linux_x86_64");
    emitter.instruction("cmp r8d, 109");                                        // detect the trailing 'm' multiline modifier
    emitter.instruction("jne __rt_preg_strip_flag_s_linux_x86_64");             // try the next supported regex modifier
    emitter.instruction("or rcx, 2");                                           // record REG_NEWLINE for multiline anchor behavior
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");          // continue scanning toward the opening delimiter
    emitter.label("__rt_preg_strip_flag_s_linux_x86_64");
    emitter.instruction("cmp r8d, 115");                                        // detect the trailing 's' dotall modifier
    emitter.instruction("jne __rt_preg_strip_flag_u_linux_x86_64");             // try the next supported regex modifier
    emitter.instruction("or rcx, 16");                                          // record REG_DOTALL so '.' can match newlines
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");          // continue scanning toward the opening delimiter
    emitter.label("__rt_preg_strip_flag_u_linux_x86_64");
    emitter.instruction("cmp r8d, 117");                                        // detect the trailing 'u' UTF-8 modifier
    emitter.instruction("jne __rt_preg_strip_flag_U_linux_x86_64");             // try the next supported regex modifier
    emitter.instruction("or rcx, 1088");                                        // record REG_UTF | REG_UCP for Unicode-aware PCRE2 matching
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");          // continue scanning toward the opening delimiter
    emitter.label("__rt_preg_strip_flag_U_linux_x86_64");
    emitter.instruction("cmp r8d, 85");                                         // detect the trailing 'U' ungreedy modifier
    emitter.instruction("jne __rt_preg_strip_flag_x_linux_x86_64");            // try the next supported regex modifier
    emitter.instruction("or rcx, 512");                                         // record REG_UNGREEDY for inverted quantifier greediness
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_x_linux_x86_64");
    emitter.instruction("cmp r8d, 120");                                        // detect the trailing 'x' extended modifier
    emitter.instruction("jne __rt_preg_strip_flag_A_linux_x86_64");
    emitter.instruction("or rcx, 4096");                                        // crate-private extended flag (0x1000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_A_linux_x86_64");
    emitter.instruction("cmp r8d, 65");                                         // detect the trailing 'A' anchored modifier
    emitter.instruction("jne __rt_preg_strip_flag_D_linux_x86_64");
    emitter.instruction("or rcx, 8192");                                        // crate-private anchored flag (0x2000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_D_linux_x86_64");
    emitter.instruction("cmp r8d, 68");                                         // detect the trailing 'D' dollar-end-only modifier
    emitter.instruction("jne __rt_preg_strip_flag_n_linux_x86_64");
    emitter.instruction("or rcx, 16384");                                       // crate-private dollar-end-only flag (0x4000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_n_linux_x86_64");
    emitter.instruction("cmp r8d, 110");                                        // detect the trailing 'n' no-auto-capture modifier
    emitter.instruction("jne __rt_preg_strip_flag_J_linux_x86_64");
    emitter.instruction("or rcx, 32768");                                       // crate-private no-auto-capture flag (0x8000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_J_linux_x86_64");
    emitter.instruction("cmp r8d, 74");                                         // detect the trailing 'J' duplicate-names modifier
    emitter.instruction("jne __rt_preg_strip_flag_S_linux_x86_64");
    emitter.instruction("or rcx, 65536");                                       // crate-private dup-names flag (0x10000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_S_linux_x86_64");
    emitter.instruction("cmp r8d, 83");                                         // 'S' study modifier: accepted, no behavioral change
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 88");                                         // 'X' extra modifier: accepted, no behavioral change
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 32");                                         // whitespace between modifiers is ignored
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 9");                                          // tab
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 10");                                         // line feed
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 13");                                         // carriage return
    emitter.instruction("je __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("cmp r8d, 101");                                        // 'e' modifier was removed in PHP 7: fail like php-src
    emitter.instruction("jne __rt_preg_strip_flag_unknown_linux_x86_64");
    emitter.instruction("or rcx, 131072");                                      // crate-private removed-/e flag (0x20000)
    emitter.instruction("jmp __rt_preg_strip_skip_flag_linux_x86_64");
    emitter.label("__rt_preg_strip_flag_unknown_linux_x86_64");
    emitter.instruction("or rcx, 262144");                                      // unknown modifier: crate-private failure flag (0x40000)

    emitter.label("__rt_preg_strip_skip_flag_linux_x86_64");
    emitter.instruction("sub r9, 1");                                           // move the reverse scan cursor one byte closer to the opening delimiter
    emitter.instruction("jmp __rt_preg_strip_scan_linux_x86_64");               // continue scanning for the closing delimiter and trailing regex modifiers

    emitter.label("__rt_preg_strip_found_linux_x86_64");
    emitter.instruction("add rax, 1");                                          // skip the opening '/' delimiter so the stripped pattern starts at the first payload byte
    emitter.instruction("lea rdx, [r9 - 1]");                                   // compute the stripped payload length as closing_delimiter_index - 1

    emitter.label("__rt_preg_strip_done_linux_x86_64");
    emitter.instruction("ret");                                                 // return the stripped pattern in rax/rdx and the modifier flags in rcx
}

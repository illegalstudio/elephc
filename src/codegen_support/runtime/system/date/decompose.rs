//! Purpose:
//! Emits `__rt_tm_fill`, the single timestamp decomposition shared by `date()`, `gmdate()`,
//! `getdate()` and `localtime()`. It never depends on libc `gmtime`/`localtime` succeeding.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::date::emit_date()` and the `getdate`/`localtime`
//!   emitters, through `bl __rt_tm_fill` (`call` on x86_64).
//!
//! Key details:
//! - Contract: AArch64 `x0` = Unix timestamp, `x1` = 1 for UTC / 0 for local time;
//!   x86_64 `rdi` / `rsi` respectively. The result register holds a pointer to the static
//!   `_date_tm_buf`, laid out like libc's `struct tm` (`tm_sec` at 0 through `tm_isdst` at 32,
//!   `tm_gmtoff` at 40, `tm_zone` at 48) plus the full signed 64-bit Gregorian year at 56.
//! - libc stores the year in an `int` and returns NULL when a timestamp is out of its range
//!   (PHP never fails on a 64-bit timestamp, and dereferencing that NULL crashed `date()`). So
//!   local time asks `localtime_r` first and keeps its answer when it has one. When it has none,
//!   only the UTC offset, DST flag and zone abbreviation are borrowed from `localtime_r` on an
//!   equivalent timestamp inside a representable window: the Gregorian calendar repeats exactly
//!   every 400 years (146097 days, a whole number of weeks), so shifting by multiples of
//!   12622780800 seconds keeps every date-based DST rule intact.
//! - The calendar fields themselves (and every UTC decomposition) come from Howard Hinnant's
//!   `civil_from_days` over floor-divided days, in 64-bit signed arithmetic, so the whole
//!   `i64` timestamp range works, negative years included.
//! - The buffer is static like libc's own `localtime` result: callers consume it before the
//!   next decomposition.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Seconds in 400 Gregorian years (146097 days), the calendar's exact repeat period.
const CYCLE_SECONDS: i64 = 12_622_780_800;

/// Emits `__rt_tm_fill` for the active target.
pub(super) fn emit_tm_fill(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: tm_fill (64-bit timestamp decomposition) ---");
    emitter.label_global("__rt_tm_fill");
    match emitter.target.arch {
        Arch::AArch64 => emit_tm_fill_aarch64(emitter),
        Arch::X86_64 => emit_tm_fill_x86_64(emitter),
    }
}

/// Emits the AArch64 body. Frame: `[sp]` timestamp, `[sp, #8]` UTC flag, `[sp, #16]` buffer,
/// `[sp, #24]` shifted timestamp, `[sp, #48]` saved frame linkage.
fn emit_tm_fill_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #64");                                     // reserve the decomposition frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // keep the timestamp across libc calls
    emitter.instruction("str x1, [sp, #8]");                                    // keep the UTC flag
    abi::emit_symbol_address(emitter, "x9", "_date_tm_buf");
    emitter.instruction("str x9, [sp, #16]");                                   // keep the static tm buffer address
    emitter.instruction("cbnz x1, __rt_tm_fill_utc");                           // UTC never needs libc
    emitter.instruction("add x0, sp, #0");                                      // x0 = &timestamp
    emitter.instruction("mov x1, x9");                                          // x1 = result buffer
    emitter.bl_c("localtime_r");
    emitter.instruction("cbz x0, __rt_tm_fill_shift");                          // out of libc's range: borrow the zone data
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the buffer address
    emitter.instruction("ldrsw x10, [x9, #20]");                                // x10 = tm_year (years since 1900)
    emitter.instruction("add x10, x10, #1900");                                 // x10 = full Gregorian year
    emitter.instruction("str x10, [x9, #56]");                                  // publish the 64-bit year
    emitter.instruction("mov x0, x9");                                          // return the libc-filled buffer
    emitter.instruction("b __rt_tm_fill_done");                                 // nothing else to compute

    // -- the timestamp is outside libc's range: learn the zone from an equivalent one --
    emitter.label("__rt_tm_fill_shift");
    emitter.instruction("ldr x0, [sp, #0]");                                    // x0 = the original timestamp
    abi::emit_load_int_immediate(emitter, "x1", CYCLE_SECONDS);
    emitter.instruction("sdiv x2, x0, x1");                                     // x2 = truncated 400-year cycle count
    emitter.instruction("msub x3, x2, x1, x0");                                 // x3 = remainder, with the dividend's sign
    emitter.instruction("cmp x3, #0");                                          // negative remainder?
    emitter.instruction("b.ge __rt_tm_fill_shift_pos");                         // already inside one cycle
    emitter.instruction("add x3, x3, x1");                                      // floor the remainder into [0, cycle)
    emitter.label("__rt_tm_fill_shift_pos");
    abi::emit_load_int_immediate(emitter, "x4", CYCLE_SECONDS * 5);
    emitter.instruction("ldr x5, [sp, #0]");                                    // x5 = the original timestamp
    emitter.instruction("cmp x5, #0");                                          // before or after the epoch?
    emitter.instruction("b.lt __rt_tm_fill_shift_past");                        // far past keeps the zone's earliest (LMT) rules
    emitter.instruction("add x3, x3, x4");                                      // move into years ~3970-4370, which libc represents
    emitter.instruction("b __rt_tm_fill_shifted");                              // shifted timestamp ready
    emitter.label("__rt_tm_fill_shift_past");
    emitter.instruction("sub x3, x3, x4");                                      // move into years ~-30..370, before any transition
    emitter.label("__rt_tm_fill_shifted");
    emitter.instruction("str x3, [sp, #24]");                                   // keep the shifted timestamp addressable
    emitter.instruction("add x0, sp, #24");                                     // x0 = &shifted timestamp
    emitter.instruction("ldr x1, [sp, #16]");                                   // x1 = result buffer
    emitter.bl_c("localtime_r");
    emitter.instruction("cbnz x0, __rt_tm_fill_calendar");                      // zone data borrowed: compute the calendar fields
    emitter.label("__rt_tm_fill_utc");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the buffer address
    emitter.instruction("str xzr, [x9, #40]");                                  // tm_gmtoff = 0
    emitter.instruction("str wzr, [x9, #32]");                                  // tm_isdst = 0
    emitter.instruction("str xzr, [x9, #48]");                                  // tm_zone = none

    // -- own Gregorian calendar: days since the epoch, then civil_from_days --
    emitter.label("__rt_tm_fill_calendar");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the buffer address
    emitter.instruction("ldr x0, [sp, #0]");                                    // x0 = timestamp
    emitter.instruction("ldr x10, [x9, #40]");                                  // x10 = UTC offset in seconds
    emitter.instruction("add x0, x0, x10");                                     // x0 = local seconds since the epoch
    emitter.instruction("mov x1, #20864");                                      // low half of 86400
    emitter.instruction("movk x1, #1, lsl #16");                                // x1 = 86400 seconds per day
    emitter.instruction("sdiv x2, x0, x1");                                     // x2 = truncated day count
    emitter.instruction("msub x3, x2, x1, x0");                                 // x3 = seconds into the day
    emitter.instruction("cmp x3, #0");                                          // before midnight?
    emitter.instruction("b.ge __rt_tm_fill_day_ok");                            // already inside the day
    emitter.instruction("add x3, x3, x1");                                      // floor the seconds into [0, 86400)
    emitter.instruction("sub x2, x2, #1");                                      // and step the day count back
    emitter.label("__rt_tm_fill_day_ok");
    emitter.instruction("mov x4, #3600");                                       // seconds per hour
    emitter.instruction("udiv x5, x3, x4");                                     // x5 = hour
    emitter.instruction("msub x6, x5, x4, x3");                                 // x6 = seconds into the hour
    emitter.instruction("mov x4, #60");                                         // seconds per minute
    emitter.instruction("udiv x7, x6, x4");                                     // x7 = minute
    emitter.instruction("msub x8, x7, x4, x6");                                 // x8 = second
    emitter.instruction("str w8, [x9, #0]");                                    // tm_sec
    emitter.instruction("str w7, [x9, #4]");                                    // tm_min
    emitter.instruction("str w5, [x9, #8]");                                    // tm_hour
    emitter.instruction("add x4, x2, #4");                                      // 1970-01-01 was a Thursday (4)
    emitter.instruction("mov x5, #7");                                          // days per week
    emitter.instruction("sdiv x6, x4, x5");                                     // x6 = truncated week count
    emitter.instruction("msub x7, x6, x5, x4");                                 // x7 = weekday, signed
    emitter.instruction("cmp x7, #0");                                          // negative weekday?
    emitter.instruction("b.ge __rt_tm_fill_wday_ok");                           // already in 0..6
    emitter.instruction("add x7, x7, #7");                                      // floor the weekday into 0..6
    emitter.label("__rt_tm_fill_wday_ok");
    emitter.instruction("str w7, [x9, #24]");                                   // tm_wday (0 = Sunday)
    emitter.instruction("movz x4, #0xFA6C");                                    // low half of 719468
    emitter.instruction("movk x4, #0xA, lsl #16");                              // x4 = days from 0000-03-01 to 1970-01-01
    emitter.instruction("add x4, x2, x4");                                      // x4 = days since 0000-03-01
    emitter.instruction("movz x5, #0x3AB1");                                    // low half of 146097
    emitter.instruction("movk x5, #0x2, lsl #16");                              // x5 = days per 400-year era
    emitter.instruction("sdiv x6, x4, x5");                                     // x6 = truncated era
    emitter.instruction("msub x7, x6, x5, x4");                                 // x7 = day of era, signed
    emitter.instruction("cmp x7, #0");                                          // negative day of era?
    emitter.instruction("b.ge __rt_tm_fill_era_ok");                            // already in the era
    emitter.instruction("add x7, x7, x5");                                      // floor the day of era
    emitter.instruction("sub x6, x6, #1");                                      // and step the era back
    emitter.label("__rt_tm_fill_era_ok");
    emitter.instruction("mov x10, #1460");                                      // days per 4 years
    emitter.instruction("udiv x11, x7, x10");                                   // doe / 1460
    emitter.instruction("sub x12, x7, x11");                                    // doe - doe/1460
    emitter.instruction("mov x10, #36524");                                     // days per 100 years
    emitter.instruction("udiv x11, x7, x10");                                   // doe / 36524
    emitter.instruction("add x12, x12, x11");                                   // + doe/36524
    emitter.instruction("movz x10, #0x3AB0");                                   // low half of 146096
    emitter.instruction("movk x10, #0x2, lsl #16");                             // x10 = days per era minus one
    emitter.instruction("udiv x11, x7, x10");                                   // doe / 146096
    emitter.instruction("sub x12, x12, x11");                                   // - doe/146096
    emitter.instruction("mov x10, #365");                                       // days per common year
    emitter.instruction("udiv x13, x12, x10");                                  // x13 = year of era
    emitter.instruction("mov x10, #400");                                       // years per era
    emitter.instruction("madd x14, x6, x10, x13");                              // x14 = year counted from March
    emitter.instruction("mov x10, #365");                                       // days per common year
    emitter.instruction("mul x11, x13, x10");                                   // 365 * yoe
    emitter.instruction("lsr x12, x13, #2");                                    // yoe / 4
    emitter.instruction("add x11, x11, x12");                                   // + yoe/4
    emitter.instruction("mov x10, #100");                                       // years per century
    emitter.instruction("udiv x12, x13, x10");                                  // yoe / 100
    emitter.instruction("sub x11, x11, x12");                                   // - yoe/100
    emitter.instruction("sub x15, x7, x11");                                    // x15 = day of the March-based year
    emitter.instruction("mov x10, #5");                                         // month length factor
    emitter.instruction("mul x11, x15, x10");                                   // 5 * doy
    emitter.instruction("add x11, x11, #2");                                    // 5 * doy + 2
    emitter.instruction("mov x10, #153");                                       // days per five months
    emitter.instruction("udiv x16, x11, x10");                                  // x16 = month counted from March
    emitter.instruction("mul x11, x16, x10");                                   // 153 * mp
    emitter.instruction("add x11, x11, #2");                                    // 153 * mp + 2
    emitter.instruction("mov x10, #5");                                         // month length divisor
    emitter.instruction("udiv x11, x11, x10");                                  // days before this month
    emitter.instruction("sub x17, x15, x11");                                   // doy - days before the month
    emitter.instruction("add x17, x17, #1");                                    // x17 = day of month
    emitter.instruction("cmp x16, #10");                                        // January or February?
    emitter.instruction("b.ge __rt_tm_fill_jan_feb");                           // months 10 and 11 map to January and February
    emitter.instruction("add x12, x16, #3");                                    // March..December
    emitter.instruction("b __rt_tm_fill_month_ok");                             // month number ready
    emitter.label("__rt_tm_fill_jan_feb");
    emitter.instruction("sub x12, x16, #9");                                    // January or February
    emitter.instruction("add x14, x14, #1");                                    // which belong to the next civil year
    emitter.label("__rt_tm_fill_month_ok");
    emitter.instruction("str w17, [x9, #12]");                                  // tm_mday
    emitter.instruction("sub x10, x12, #1");                                    // zero-based month
    emitter.instruction("str w10, [x9, #16]");                                  // tm_mon
    emitter.instruction("str x14, [x9, #56]");                                  // 64-bit Gregorian year
    emitter.instruction("sub x10, x14, #1900");                                 // years since 1900
    emitter.instruction("str w10, [x9, #20]");                                  // tm_year (truncated like an int)
    emitter.instruction("cmp x12, #2");                                         // January or February?
    emitter.instruction("b.le __rt_tm_fill_yday_early");                        // those count from the previous March
    emitter.instruction("mov x0, x14");                                         // x0 = year for the leap test
    emitter.instruction("bl __rt_date_is_leap");                                // x0 = 1 in a leap year
    emitter.instruction("add x11, x15, #59");                                   // days before March in a common year
    emitter.instruction("add x11, x11, x0");                                    // plus the leap day
    emitter.instruction("b __rt_tm_fill_yday_store");                           // store the day of year
    emitter.label("__rt_tm_fill_yday_early");
    emitter.instruction("sub x11, x15, #306");                                  // January 1st sits 306 days after March 1st
    emitter.label("__rt_tm_fill_yday_store");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the buffer after the leap helper
    emitter.instruction("str w11, [x9, #28]");                                  // tm_yday
    emitter.instruction("mov x0, x9");                                          // return the buffer
    emitter.label("__rt_tm_fill_done");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // return the filled buffer

    // -- __rt_date_is_leap: x0 = signed year -> x0 = 1 when it is a Gregorian leap year --
    emitter.blank();
    emitter.label_global("__rt_date_is_leap");
    emitter.instruction("mov x1, #4");                                          // divisor 4
    emitter.instruction("sdiv x2, x0, x1");                                     // year / 4
    emitter.instruction("msub x2, x2, x1, x0");                                 // year % 4, sign of the year
    emitter.instruction("cbnz x2, __rt_date_is_leap_no");                       // not divisible by 4: common year
    emitter.instruction("mov x1, #100");                                        // divisor 100
    emitter.instruction("sdiv x2, x0, x1");                                     // year / 100
    emitter.instruction("msub x2, x2, x1, x0");                                 // year % 100
    emitter.instruction("cbnz x2, __rt_date_is_leap_yes");                      // divisible by 4 but not 100: leap year
    emitter.instruction("mov x1, #400");                                        // divisor 400
    emitter.instruction("sdiv x2, x0, x1");                                     // year / 400
    emitter.instruction("msub x2, x2, x1, x0");                                 // year % 400
    emitter.instruction("cbnz x2, __rt_date_is_leap_no");                       // century not divisible by 400: common year
    emitter.label("__rt_date_is_leap_yes");
    emitter.instruction("mov x0, #1");                                          // leap year
    emitter.instruction("ret");                                                 // return the flag
    emitter.label("__rt_date_is_leap_no");
    emitter.instruction("mov x0, #0");                                          // common year
    emitter.instruction("ret");                                                 // return the flag
}

/// Emits the x86_64 body, using the same algorithm as the AArch64 one. Frame: `[rbp - 8]`
/// timestamp, `[rbp - 16]` UTC flag, `[rbp - 24]` buffer, `[rbp - 32]` shifted timestamp.
fn emit_tm_fill_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 48");                                         // reserve the decomposition frame, keeping calls aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the timestamp across libc calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the UTC flag
    abi::emit_symbol_address(emitter, "r9", "_date_tm_buf");
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // keep the static tm buffer address
    emitter.instruction("test rsi, rsi");                                       // UTC requested?
    emitter.instruction("jnz __rt_tm_fill_utc");                                // UTC never needs libc
    emitter.instruction("lea rdi, [rbp - 8]");                                  // rdi = &timestamp
    emitter.instruction("mov rsi, r9");                                         // rsi = result buffer
    emitter.bl_c("localtime_r");
    emitter.instruction("test rax, rax");                                       // did libc fill the buffer?
    emitter.instruction("jz __rt_tm_fill_shift");                               // out of libc's range: borrow the zone data
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the buffer address
    emitter.instruction("movsxd rax, DWORD PTR [r9 + 20]");                     // rax = tm_year (years since 1900)
    emitter.instruction("add rax, 1900");                                       // rax = full Gregorian year
    emitter.instruction("mov QWORD PTR [r9 + 56], rax");                        // publish the 64-bit year
    emitter.instruction("mov rax, r9");                                         // return the libc-filled buffer
    emitter.instruction("jmp __rt_tm_fill_done");                               // nothing else to compute

    // -- the timestamp is outside libc's range: learn the zone from an equivalent one --
    emitter.label("__rt_tm_fill_shift");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // rax = the original timestamp
    abi::emit_load_int_immediate(emitter, "rcx", CYCLE_SECONDS);
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("idiv rcx");                                            // rdx = remainder with the dividend's sign
    emitter.instruction("test rdx, rdx");                                       // negative remainder?
    emitter.instruction("jns __rt_tm_fill_shift_pos");                          // already inside one cycle
    emitter.instruction("add rdx, rcx");                                        // floor the remainder into [0, cycle)
    emitter.label("__rt_tm_fill_shift_pos");
    abi::emit_load_int_immediate(emitter, "rax", CYCLE_SECONDS * 5);
    emitter.instruction("cmp QWORD PTR [rbp - 8], 0");                          // before or after the epoch?
    emitter.instruction("jl __rt_tm_fill_shift_past");                          // far past keeps the zone's earliest (LMT) rules
    emitter.instruction("add rdx, rax");                                        // move into years ~3970-4370, which libc represents
    emitter.instruction("jmp __rt_tm_fill_shifted");                            // shifted timestamp ready
    emitter.label("__rt_tm_fill_shift_past");
    emitter.instruction("sub rdx, rax");                                        // move into years ~-30..370, before any transition
    emitter.label("__rt_tm_fill_shifted");
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // keep the shifted timestamp addressable
    emitter.instruction("lea rdi, [rbp - 32]");                                 // rdi = &shifted timestamp
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // rsi = result buffer
    emitter.bl_c("localtime_r");
    emitter.instruction("test rax, rax");                                       // did libc give the zone data?
    emitter.instruction("jnz __rt_tm_fill_calendar");                           // zone data borrowed: compute the calendar fields
    emitter.label("__rt_tm_fill_utc");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the buffer address
    emitter.instruction("mov QWORD PTR [r9 + 40], 0");                          // tm_gmtoff = 0
    emitter.instruction("mov DWORD PTR [r9 + 32], 0");                          // tm_isdst = 0
    emitter.instruction("mov QWORD PTR [r9 + 48], 0");                          // tm_zone = none

    // -- own Gregorian calendar: days since the epoch, then civil_from_days --
    emitter.label("__rt_tm_fill_calendar");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the buffer address
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // rax = timestamp
    emitter.instruction("add rax, QWORD PTR [r9 + 40]");                        // rax = local seconds since the epoch
    emitter.instruction("mov rcx, 86400");                                      // seconds per day
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("idiv rcx");                                            // rax = truncated days, rdx = seconds into the day
    emitter.instruction("test rdx, rdx");                                       // before midnight?
    emitter.instruction("jns __rt_tm_fill_day_ok");                             // already inside the day
    emitter.instruction("add rdx, rcx");                                        // floor the seconds into [0, 86400)
    emitter.instruction("sub rax, 1");                                          // and step the day count back
    emitter.label("__rt_tm_fill_day_ok");
    emitter.instruction("mov r8, rax");                                         // r8 = days since the epoch
    emitter.instruction("mov rax, rdx");                                        // rax = seconds into the day
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 3600");                                       // seconds per hour
    emitter.instruction("div rcx");                                             // rax = hour, rdx = seconds into the hour
    emitter.instruction("mov r10, rax");                                        // r10 = hour
    emitter.instruction("mov rax, rdx");                                        // rax = seconds into the hour
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 60");                                         // seconds per minute
    emitter.instruction("div rcx");                                             // rax = minute, rdx = second
    emitter.instruction("mov DWORD PTR [r9 + 0], edx");                         // tm_sec
    emitter.instruction("mov DWORD PTR [r9 + 4], eax");                         // tm_min
    emitter.instruction("mov DWORD PTR [r9 + 8], r10d");                        // tm_hour
    emitter.instruction("lea rax, [r8 + 4]");                                   // 1970-01-01 was a Thursday (4)
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("mov rcx, 7");                                          // days per week
    emitter.instruction("idiv rcx");                                            // rdx = weekday, signed
    emitter.instruction("test rdx, rdx");                                       // negative weekday?
    emitter.instruction("jns __rt_tm_fill_wday_ok");                            // already in 0..6
    emitter.instruction("add rdx, 7");                                          // floor the weekday into 0..6
    emitter.label("__rt_tm_fill_wday_ok");
    emitter.instruction("mov DWORD PTR [r9 + 24], edx");                        // tm_wday (0 = Sunday)
    emitter.instruction("lea rax, [r8 + 719468]");                              // rax = days since 0000-03-01
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("mov rcx, 146097");                                     // days per 400-year era
    emitter.instruction("idiv rcx");                                            // rax = truncated era, rdx = day of era
    emitter.instruction("test rdx, rdx");                                       // negative day of era?
    emitter.instruction("jns __rt_tm_fill_era_ok");                             // already in the era
    emitter.instruction("add rdx, rcx");                                        // floor the day of era
    emitter.instruction("sub rax, 1");                                          // and step the era back
    emitter.label("__rt_tm_fill_era_ok");
    emitter.instruction("mov r10, rax");                                        // r10 = era
    emitter.instruction("mov r11, rdx");                                        // r11 = day of era
    emitter.instruction("mov rax, r11");                                        // rax = doe
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 1460");                                       // days per 4 years
    emitter.instruction("div rcx");                                             // doe / 1460
    emitter.instruction("mov rsi, r11");                                        // rsi = doe
    emitter.instruction("sub rsi, rax");                                        // doe - doe/1460
    emitter.instruction("mov rax, r11");                                        // rax = doe
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 36524");                                      // days per 100 years
    emitter.instruction("div rcx");                                             // doe / 36524
    emitter.instruction("add rsi, rax");                                        // + doe/36524
    emitter.instruction("mov rax, r11");                                        // rax = doe
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 146096");                                     // days per era minus one
    emitter.instruction("div rcx");                                             // doe / 146096
    emitter.instruction("sub rsi, rax");                                        // - doe/146096
    emitter.instruction("mov rax, rsi");                                        // rax = numerator for the year of era
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 365");                                        // days per common year
    emitter.instruction("div rcx");                                             // rax = year of era
    emitter.instruction("mov rsi, rax");                                        // rsi = year of era
    emitter.instruction("imul rdi, r10, 400");                                  // rdi = era * 400
    emitter.instruction("add rdi, rsi");                                        // rdi = year counted from March
    emitter.instruction("mov rax, rsi");                                        // rax = yoe
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 100");                                        // years per century
    emitter.instruction("div rcx");                                             // yoe / 100
    emitter.instruction("mov r8, rax");                                         // r8 = yoe / 100
    emitter.instruction("imul rax, rsi, 365");                                  // 365 * yoe
    emitter.instruction("mov rcx, rsi");                                        // rcx = yoe
    emitter.instruction("shr rcx, 2");                                          // yoe / 4
    emitter.instruction("add rax, rcx");                                        // + yoe/4
    emitter.instruction("sub rax, r8");                                         // - yoe/100
    emitter.instruction("sub r11, rax");                                        // r11 = day of the March-based year
    emitter.instruction("lea rax, [r11 + r11*4 + 2]");                          // 5 * doy + 2
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 153");                                        // days per five months
    emitter.instruction("div rcx");                                             // rax = month counted from March
    emitter.instruction("mov r10, rax");                                        // r10 = month counted from March
    emitter.instruction("imul rax, r10, 153");                                  // 153 * mp
    emitter.instruction("add rax, 2");                                          // 153 * mp + 2
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("mov rcx, 5");                                          // month length divisor
    emitter.instruction("div rcx");                                             // days before this month
    emitter.instruction("mov r8, r11");                                         // r8 = doy
    emitter.instruction("sub r8, rax");                                         // doy - days before the month
    emitter.instruction("add r8, 1");                                           // r8 = day of month
    emitter.instruction("cmp r10, 10");                                         // January or February?
    emitter.instruction("jge __rt_tm_fill_jan_feb");                            // months 10 and 11 map to January and February
    emitter.instruction("lea rax, [r10 + 3]");                                  // March..December
    emitter.instruction("jmp __rt_tm_fill_month_ok");                           // month number ready
    emitter.label("__rt_tm_fill_jan_feb");
    emitter.instruction("lea rax, [r10 - 9]");                                  // January or February
    emitter.instruction("add rdi, 1");                                          // which belong to the next civil year
    emitter.label("__rt_tm_fill_month_ok");
    emitter.instruction("mov DWORD PTR [r9 + 12], r8d");                        // tm_mday
    emitter.instruction("lea ecx, [rax - 1]");                                  // zero-based month
    emitter.instruction("mov DWORD PTR [r9 + 16], ecx");                        // tm_mon
    emitter.instruction("mov QWORD PTR [r9 + 56], rdi");                        // 64-bit Gregorian year
    emitter.instruction("lea ecx, [rdi - 1900]");                               // years since 1900
    emitter.instruction("mov DWORD PTR [r9 + 20], ecx");                        // tm_year (truncated like an int)
    emitter.instruction("cmp rax, 2");                                          // January or February?
    emitter.instruction("jle __rt_tm_fill_yday_early");                         // those count from the previous March
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // keep the day of the March-based year
    emitter.instruction("call __rt_date_is_leap");                              // rax = 1 in a leap year (rdi = year)
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the buffer after the helper
    emitter.instruction("add rax, QWORD PTR [rbp - 32]");                       // plus the day of the March-based year
    emitter.instruction("add rax, 59");                                         // plus the days before March
    emitter.instruction("jmp __rt_tm_fill_yday_store");                         // store the day of year
    emitter.label("__rt_tm_fill_yday_early");
    emitter.instruction("lea rax, [r11 - 306]");                                // January 1st sits 306 days after March 1st
    emitter.label("__rt_tm_fill_yday_store");
    emitter.instruction("mov DWORD PTR [r9 + 28], eax");                        // tm_yday
    emitter.instruction("mov rax, r9");                                         // return the buffer
    emitter.label("__rt_tm_fill_done");
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.instruction("ret");                                                 // return the filled buffer

    // -- __rt_date_is_leap: rdi = signed year -> rax = 1 when it is a Gregorian leap year --
    emitter.blank();
    emitter.label_global("__rt_date_is_leap");
    emitter.instruction("mov rax, rdi");                                        // rax = year
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("mov rcx, 4");                                          // divisor 4
    emitter.instruction("idiv rcx");                                            // rdx = year % 4
    emitter.instruction("test rdx, rdx");                                       // divisible by 4?
    emitter.instruction("jnz __rt_date_is_leap_no");                            // not divisible by 4: common year
    emitter.instruction("mov rax, rdi");                                        // rax = year
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("mov rcx, 100");                                        // divisor 100
    emitter.instruction("idiv rcx");                                            // rdx = year % 100
    emitter.instruction("test rdx, rdx");                                       // divisible by 100?
    emitter.instruction("jnz __rt_date_is_leap_yes");                           // divisible by 4 but not 100: leap year
    emitter.instruction("mov rax, rdi");                                        // rax = year
    emitter.instruction("cqo");                                                 // sign-extend for the signed division
    emitter.instruction("mov rcx, 400");                                        // divisor 400
    emitter.instruction("idiv rcx");                                            // rdx = year % 400
    emitter.instruction("test rdx, rdx");                                       // divisible by 400?
    emitter.instruction("jnz __rt_date_is_leap_no");                            // century not divisible by 400: common year
    emitter.label("__rt_date_is_leap_yes");
    emitter.instruction("mov eax, 1");                                          // leap year
    emitter.instruction("ret");                                                 // return the flag
    emitter.label("__rt_date_is_leap_no");
    emitter.instruction("xor eax, eax");                                        // common year
    emitter.instruction("ret");                                                 // return the flag
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The decomposition assembles for every supported target, never calls the non-reentrant libc
    /// `localtime`/`gmtime` (whose NULL result for out-of-range timestamps used to be
    /// dereferenced), and asks `localtime_r` at most for the zone data.
    #[test]
    fn tm_fill_emits_on_every_supported_target_without_gmtime() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_tm_fill(&mut emitter);
            let output = emitter.output();
            assert!(output.contains("__rt_tm_fill:"), "{name}");
            assert!(output.contains("__rt_date_is_leap:"), "{name}");
            assert!(output.contains(&target.extern_symbol("localtime_r")), "{name}");
            for forbidden in ["gmtime", "timegm"] {
                assert!(!output.contains(forbidden), "{name}: {forbidden}");
            }
            assert!(!output.contains(&format!("{}\n", target.extern_symbol("localtime"))), "{name}");
        }
    }
}

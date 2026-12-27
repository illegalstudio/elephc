//! Purpose:
//! Emits the `__rt_fgetcsv`, `__rt_fgets` runtime helper assembly for fgetcsv.
//! Keeps PHP filesystem/resource behavior, libc calls, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Reads one line from a file descriptor and parses it as CSV, returning an array of field strings.
/// Input:  x0=fd (file descriptor)
/// Output: x0=array pointer (indexed array of owned string field values)
///
/// Uses `__rt_fgets` to read a line, then scans the line byte-by-byte handling:
/// - Comma-separated unquoted fields
/// - Quoted fields with RFC 4180 escaped-quote support (`""` → `"`)
/// - Trailing `\n` and `\r` as field terminators
///
/// Stack frame: 80 bytes for parsing state (line ptr/len, field start/length, in_quotes flag).
/// Returns an array allocated via `__rt_array_new` with 64-field initial capacity.
pub fn emit_fgetcsv(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fgetcsv_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #80");                                     // allocate 80 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish new frame pointer

    // -- read one line from fd --
    emitter.instruction("bl __rt_fgets");                                       // read line, x1=ptr, x2=len
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save line ptr and len
    emitter.instruction("cbz x2, __rt_fgetcsv_eof");                            // nothing read at all is EOF, which PHP reports as false

    // -- create a new string array (capacity = 64 fields) --
    emitter.instruction("mov x0, #64");                                         // initial capacity of 64 elements
    emitter.instruction("mov x1, #16");                                         // element size = 16 bytes (ptr + len)
    emitter.instruction("bl __rt_array_new");                                   // create array, x0=array pointer
    emitter.instruction("str x0, [sp, #16]");                                   // save array pointer

    // -- set up CSV parsing state --
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload line ptr and len
    emitter.instruction("add x3, x1, x2");                                      // x3 = end pointer (ptr + len)
    emitter.instruction("mov x4, x1");                                          // x4 = current field start
    emitter.instruction("mov x5, #0");                                          // x5 = current field length (logical, after un-doubling "")
    emitter.instruction("mov x6, #0");                                          // x6 = in_quotes flag (0=no, 1=yes)
    emitter.instruction("mov x9, #0");                                          // x9 = current field raw length (counts both bytes of escaped quotes)

    // -- main parsing loop --
    emitter.label("__rt_fgetcsv_loop");
    emitter.instruction("cmp x1, x3");                                          // check if at end of line
    emitter.instruction("b.hs __rt_fgetcsv_push_last");                         // if at end, push final field

    // -- load current character --
    emitter.instruction("ldrb w7, [x1], #1");                                   // load byte and advance pointer

    // -- strip trailing \n or \r --
    emitter.instruction("cmp w7, #0x0A");                                       // check for newline
    emitter.instruction("b.eq __rt_fgetcsv_check_end");                         // handle newline
    emitter.instruction("cmp w7, #0x0D");                                       // check for carriage return
    emitter.instruction("b.eq __rt_fgetcsv_check_end");                         // handle carriage return

    // -- check if inside quotes --
    emitter.instruction("cbnz x6, __rt_fgetcsv_inquote");                       // if in quotes, handle quoted context

    // -- unquoted context: check for comma or opening quote --
    emitter.instruction("cmp w7, #0x2C");                                       // check for comma
    emitter.instruction("b.eq __rt_fgetcsv_comma");                             // if comma, push current field
    emitter.instruction("cmp w7, #0x22");                                       // check for double quote
    emitter.instruction("b.eq __rt_fgetcsv_open_q");                            // if quote, enter quoted mode

    // -- regular character in unquoted field --
    emitter.instruction("add x5, x5, #1");                                      // increment field length
    emitter.instruction("add x9, x9, #1");                                      // increment raw field length
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- opening quote: enter quoted mode --
    emitter.label("__rt_fgetcsv_open_q");
    emitter.instruction("mov x6, #1");                                          // set in_quotes flag
    emitter.instruction("mov x4, x1");                                          // field starts after opening quote
    emitter.instruction("mov x5, #0");                                          // reset field length
    emitter.instruction("mov x9, #0");                                          // reset raw field length
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- inside quotes: check for closing quote --
    emitter.label("__rt_fgetcsv_inquote");
    emitter.instruction("cmp w7, #0x22");                                       // check for double quote
    emitter.instruction("b.eq __rt_fgetcsv_maybe_close");                       // might be closing or escaped quote
    emitter.instruction("add x5, x5, #1");                                      // regular char, increment length
    emitter.instruction("add x9, x9, #1");                                      // increment raw field length
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- double quote inside quotes: check if escaped ("") or closing --
    emitter.label("__rt_fgetcsv_maybe_close");
    emitter.instruction("cmp x1, x3");                                          // check if at end of line
    emitter.instruction("b.hs __rt_fgetcsv_close_q");                           // if at end, it's a closing quote
    emitter.instruction("ldrb w8, [x1]");                                       // peek at next character
    emitter.instruction("cmp w8, #0x22");                                       // check if next is also quote (escaped)
    emitter.instruction("b.ne __rt_fgetcsv_close_q");                           // if not, it's a closing quote

    // -- escaped quote: skip the second quote, count one char --
    emitter.instruction("add x1, x1, #1");                                      // skip the second quote
    emitter.instruction("add x5, x5, #1");                                      // count one quote character
    emitter.instruction("add x9, x9, #2");                                      // raw length counts both quote bytes
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- closing quote: exit quoted mode --
    emitter.label("__rt_fgetcsv_close_q");
    emitter.instruction("mov x6, #0");                                          // clear in_quotes flag
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- newline/carriage return at end: treat like end of line --
    emitter.label("__rt_fgetcsv_check_end");
    emitter.instruction("cmp x1, x3");                                          // check if this is the last char
    emitter.instruction("b.lo __rt_fgetcsv_loop");                              // if more data follows, skip and continue
    // fall through to push_last

    // -- push the last field --
    emitter.label("__rt_fgetcsv_push_last");
    // -- save parsing state --
    emitter.instruction("stp x1, x3, [sp, #24]");                               // save scan ptr and end ptr
    emitter.instruction("stp x4, x5, [sp, #40]");                               // save field start and length
    emitter.instruction("str x9, [sp, #32]");                                   // save raw field length

    // -- copy field to concat_buf, un-doubling escaped quotes --
    emitter.instruction("mov x1, x4");                                          // field start pointer
    emitter.instruction("mov x2, x9");                                          // raw field length
    emitter.instruction("mov x3, x5");                                          // logical field length after un-doubling
    emitter.instruction("bl __rt_fgetcsv_undouble");                            // copy field to heap, collapsing "" to "

    // -- push field to array --
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload array pointer
    emitter.instruction("bl __rt_array_push_str");                              // push field string to array
    emitter.instruction("str x0, [sp, #16]");                                   // update array pointer after possible realloc

    // -- return array --
    emitter.instruction("ldr x0, [sp, #16]");                                   // return array pointer

    // -- restore frame and return --
    emitter.label("__rt_fgetcsv_ret");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller

    // -- end of file: a null result is what the caller boxes as PHP false --
    emitter.label("__rt_fgetcsv_eof");
    emitter.instruction("mov x0, #0");                                          // no array: the stream had nothing left to read
    emitter.instruction("b __rt_fgetcsv_ret");                                  // share the common epilogue

    // -- comma found: push current field and start new one --
    emitter.label("__rt_fgetcsv_comma");

    // -- save parsing state --
    emitter.instruction("stp x1, x3, [sp, #24]");                               // save scan ptr and end ptr
    emitter.instruction("stp x4, x5, [sp, #40]");                               // save field start and length
    emitter.instruction("str x6, [sp, #56]");                                   // save in_quotes flag
    emitter.instruction("str x9, [sp, #32]");                                   // save raw field length

    // -- copy field to concat_buf, un-doubling escaped quotes --
    emitter.instruction("mov x1, x4");                                          // field start pointer
    emitter.instruction("mov x2, x9");                                          // raw field length
    emitter.instruction("mov x3, x5");                                          // logical field length after un-doubling
    emitter.instruction("bl __rt_fgetcsv_undouble");                            // copy field to heap, collapsing "" to "

    // -- push field to array --
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload array pointer
    emitter.instruction("bl __rt_array_push_str");                              // push field string to array
    emitter.instruction("str x0, [sp, #16]");                                   // update array pointer after possible realloc

    // -- restore parsing state and reset for next field --
    emitter.instruction("ldp x1, x3, [sp, #24]");                               // restore scan ptr and end ptr
    emitter.instruction("ldr x6, [sp, #56]");                                   // restore in_quotes flag
    emitter.instruction("mov x4, x1");                                          // next field starts at current position
    emitter.instruction("mov x5, #0");                                          // reset field length
    emitter.instruction("mov x9, #0");                                          // reset raw field length
    emitter.instruction("b __rt_fgetcsv_loop");                                 // continue parsing

    // -- field copy helper: collapses escaped quotes ("" -> ") inside quoted fields --
    // Input:  x1 = raw field ptr, x2 = raw length, x3 = logical length (after un-doubling)
    // Output: x1 = owned heap ptr, x2 = logical length
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv_undouble (aarch64) ---");
    emitter.label_global("__rt_fgetcsv_undouble");
    emitter.instruction("cmp x2, x3");                                          // raw length equals logical length when no escaped quotes exist
    emitter.instruction("b.eq __rt_fgetcsv_undouble_plain");                    // plain fields take the ordinary persist path
    emitter.instruction("sub sp, sp, #48");                                     // allocate spill slots for the copy loop
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save raw source pointer and raw length
    emitter.instruction("str x3, [sp, #16]");                                   // save logical (output) length
    emitter.instruction("mov x0, x3");                                          // allocate exactly the logical length
    emitter.instruction("bl __rt_heap_alloc");                                 // x0 = owned payload pointer
    emitter.instruction("mov x6, #1");                                          // heap kind 1 = persisted elephc string
    emitter.instruction("str x6, [x0, #-8]");                                   // stamp the owned-string heap kind header
    emitter.instruction("mov x4, x0");                                          // x4 = destination cursor
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload raw source pointer and raw length
    emitter.instruction("mov x5, x1");                                          // x5 = source cursor
    emitter.instruction("mov x7, x3");                                          // x7 = output bytes remaining
    emitter.instruction("mov x8, x2");                                          // x8 = raw bytes remaining
    emitter.label("__rt_fgetcsv_undouble_loop");
    emitter.instruction("cbz x7, __rt_fgetcsv_undouble_done");                  // stop once the logical output length is reached
    emitter.instruction("ldrb w9, [x5]");                                       // load the next raw byte
    emitter.instruction("cmp w9, #0x22");                                       // is it a double quote?
    emitter.instruction("b.ne __rt_fgetcsv_undouble_copy1");                   // ordinary byte copies verbatim
    emitter.instruction("cmp x8, #2");                                          // an escaped quote needs two raw bytes
    emitter.instruction("b.lo __rt_fgetcsv_undouble_copy1");                   // a lone quote at the tail copies verbatim
    emitter.instruction("ldrb w10, [x5, #1]");                                  // peek at the byte after the quote
    emitter.instruction("cmp w10, #0x22");                                      // is it another quote (escaped "" sequence)?
    emitter.instruction("b.ne __rt_fgetcsv_undouble_copy1");                   // a lone quote copies verbatim
    emitter.instruction("strb w9, [x4], #1");                                  // store the single un-doubled quote
    emitter.instruction("add x5, x5, #2");                                      // skip both bytes of the escaped pair
    emitter.instruction("sub x8, x8, #2");                                      // consume two raw bytes
    emitter.instruction("sub x7, x7, #1");                                      // produce one output byte
    emitter.instruction("b __rt_fgetcsv_undouble_loop");                        // continue collapsing
    emitter.label("__rt_fgetcsv_undouble_copy1");
    emitter.instruction("strb w9, [x4], #1");                                  // store the byte verbatim
    emitter.instruction("add x5, x5, #1");                                      // advance one raw byte
    emitter.instruction("sub x8, x8, #1");                                      // consume one raw byte
    emitter.instruction("sub x7, x7, #1");                                      // produce one output byte
    emitter.instruction("b __rt_fgetcsv_undouble_loop");                        // continue copying
    emitter.label("__rt_fgetcsv_undouble_done");
    emitter.instruction("ldr x3, [sp, #16]");                                   // recover the logical length
    emitter.instruction("mov x2, x3");                                          // return the logical length
    emitter.instruction("sub x4, x4, x3");                                      // recover the allocation base pointer
    emitter.instruction("mov x1, x4");                                          // x1 = owned heap pointer
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate the helper frame
    emitter.instruction("ret");
    emitter.label("__rt_fgetcsv_undouble_plain");
    emitter.instruction("mov x2, x3");                                          // logical length equals raw length here
    emitter.instruction("b __rt_str_persist");                                  // plain fields use the ordinary persist copy
}

/// x86_64 Linux variant of `emit_fgetcsv` using the System V ABI.
/// Reads one line from a file descriptor and parses it as CSV, returning an array of field strings.
/// Input:  rdi=fd (file descriptor)
/// Output: rax=array pointer (indexed array of owned string field values)
///
/// Same CSV parsing logic as the ARM64 variant but uses x86_64 registers and the System V ABI.
/// Spills parser state (scan ptr, end ptr, field start, field length, in_quotes flag) to stack
/// via rbp-relative offsets to survive helper calls (`__rt_fgets`, `__rt_str_persist`, `__rt_array_push_str`).
/// Returns the result array in rax.
/// Stack: 80 bytes allocated via `sub rsp, 80` with `push rbp` / `pop rbp` frame.
fn emit_fgetcsv_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");

    emitter.instruction("push rbx");                                            // preserve rbx, which carries the raw field length across the parser loop
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while fgetcsv() keeps parsing state in stack slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the saved line metadata and CSV parser state
    emitter.instruction("sub rsp, 88");                                         // reserve aligned stack space for the line slice, result array pointer, and CSV parser bookkeeping

    emitter.instruction("call __rt_fgets");                                     // read one line from the stream helper and return it as a borrowed string slice in rax/rdx
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // preserve the borrowed line pointer across array allocation and field-persist helper calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the borrowed line length across array allocation and field-persist helper calls
    emitter.instruction("test rdx, rdx");                                       // nothing read at all is EOF, which PHP reports as false
    emitter.instruction("jz __rt_fgetcsv_eof_x86");                             // hand the caller a null result to box as false

    emitter.instruction("mov edi, 64");                                         // request an initial indexed-array capacity of 64 CSV fields
    emitter.instruction("mov esi, 16");                                         // request 16-byte payload slots because fgetcsv() stores string ptr/len pairs
    emitter.instruction("call __rt_array_new");                                 // allocate the result string array that will receive each parsed CSV field
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the result array pointer across the parser loop and helper calls

    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // current scan pointer starts at the beginning of the borrowed line slice
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // reload the borrowed line length so the end pointer can be computed once
    emitter.instruction("add r8, rcx");                                         // compute the one-past-end pointer of the borrowed line slice for parser bounds checks
    emitter.instruction("mov r9, rcx");                                         // the first CSV field initially starts at the beginning of the borrowed line slice
    emitter.instruction("xor r10d, r10d");                                      // current field length starts at zero bytes before scanning any CSV payload
    emitter.instruction("xor ebx, ebx");                                        // raw field length starts at zero (counts both bytes of escaped quotes)
    emitter.instruction("xor r11d, r11d");                                      // in_quotes flag starts false before parsing the first CSV field

    emitter.label("__rt_fgetcsv_loop_x86");
    emitter.instruction("cmp rcx, r8");                                         // has the CSV scan cursor reached the end of the borrowed line slice?
    emitter.instruction("jae __rt_fgetcsv_push_last_x86");                      // push the final field once the scan cursor reaches the line end
    emitter.instruction("movzx eax, BYTE PTR [rcx]");                           // load the current CSV byte before dispatching on commas, quotes, and line terminators
    emitter.instruction("add rcx, 1");                                          // advance the CSV scan cursor after consuming the current byte
    emitter.instruction("cmp al, 0x0A");                                        // did we just consume a newline byte from the borrowed line slice?
    emitter.instruction("je __rt_fgetcsv_check_end_x86");                       // treat a terminal newline as end-of-line instead of field payload
    emitter.instruction("cmp al, 0x0D");                                        // did we just consume a carriage return byte from the borrowed line slice?
    emitter.instruction("je __rt_fgetcsv_check_end_x86");                       // treat a terminal carriage return as end-of-line instead of field payload
    emitter.instruction("test r11, r11");                                       // are we currently inside a quoted CSV field?
    emitter.instruction("jne __rt_fgetcsv_inquote_x86");                        // dispatch to the quoted-field parser when the in_quotes flag is set
    emitter.instruction("cmp al, 0x2C");                                        // does the current byte terminate the current unquoted CSV field with a comma?
    emitter.instruction("je __rt_fgetcsv_comma_x86");                           // push the current field and start the next one when a comma is found
    emitter.instruction("cmp al, 0x22");                                        // does the current byte open a quoted CSV field?
    emitter.instruction("je __rt_fgetcsv_open_q_x86");                          // switch to quoted-field parsing when an opening quote is found
    emitter.instruction("add r10, 1");                                          // count a regular unquoted CSV payload byte toward the current field length
    emitter.instruction("add rbx, 1");                                          // count the same byte toward the raw field length
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing the remaining bytes of the borrowed line slice

    emitter.label("__rt_fgetcsv_open_q_x86");
    emitter.instruction("mov r11, 1");                                          // enter quoted-field parsing after consuming the opening quote
    emitter.instruction("mov r9, rcx");                                         // start the quoted field immediately after the opening quote byte
    emitter.instruction("xor r10d, r10d");                                      // reset the current field length so only quoted payload bytes are counted
    emitter.instruction("xor ebx, ebx");                                        // reset the raw field length
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing inside the quoted field

    emitter.label("__rt_fgetcsv_inquote_x86");
    emitter.instruction("cmp al, 0x22");                                        // did we just consume a double quote while parsing a quoted field?
    emitter.instruction("je __rt_fgetcsv_maybe_close_x86");                     // distinguish escaped quotes from closing quotes before continuing
    emitter.instruction("add r10, 1");                                          // count a regular quoted CSV payload byte toward the current field length
    emitter.instruction("add rbx, 1");                                          // count the same byte toward the raw field length
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing the quoted field payload

    emitter.label("__rt_fgetcsv_maybe_close_x86");
    emitter.instruction("cmp rcx, r8");                                         // are we at the end of the borrowed line slice right after the consumed quote?
    emitter.instruction("jae __rt_fgetcsv_close_q_x86");                        // treat the quote as closing when there is no following byte to inspect
    emitter.instruction("movzx edx, BYTE PTR [rcx]");                           // peek at the next byte to detect the escaped-quote CSV sequence \"\"
    emitter.instruction("cmp dl, 0x22");                                        // is the next byte another quote, meaning the current quote was escaped?
    emitter.instruction("jne __rt_fgetcsv_close_q_x86");                        // treat the current quote as closing when the next byte is not another quote
    emitter.instruction("add rcx, 1");                                          // skip the second quote of the escaped-quote CSV sequence
    emitter.instruction("add r10, 1");                                          // count the escaped quote as one logical payload byte in the current field length
    emitter.instruction("add rbx, 2");                                          // the raw field length counts both bytes of the escaped pair
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing after the escaped-quote sequence

    emitter.label("__rt_fgetcsv_close_q_x86");
    emitter.instruction("xor r11d, r11d");                                      // leave quoted-field parsing after consuming the closing quote
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing the remainder of the borrowed line slice

    emitter.label("__rt_fgetcsv_check_end_x86");
    emitter.instruction("cmp rcx, r8");                                         // did the newline or carriage return terminate the borrowed line slice?
    emitter.instruction("jb __rt_fgetcsv_loop_x86");                            // ignore embedded line terminators when more bytes still follow in the borrowed line slice

    emitter.label("__rt_fgetcsv_push_last_x86");
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // preserve the current scan cursor across the field-persist and array-push helper calls
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // preserve the borrowed line end pointer across the field-persist and array-push helper calls
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // preserve the current field start pointer across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // preserve the current field length across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // preserve the quoted-field flag across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 72], rbx");                       // preserve the raw field length across the helper calls
    emitter.instruction("mov rax, r9");                                         // move the current field pointer into the x86_64 field-copy input register
    emitter.instruction("mov rdx, rbx");                                        // move the raw field length into the x86_64 field-copy register
    emitter.instruction("mov rcx, r10");                                        // move the logical field length into the x86_64 field-copy register
    emitter.instruction("call __rt_fgetcsv_undouble");                          // duplicate the current CSV field, collapsing "" to ", before storing it in the result array
    emitter.instruction("mov rsi, rax");                                        // move the owned CSV field pointer into the x86_64 array-push string payload register (rdx already holds the logical length)
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the result array pointer before appending the owned CSV field string
    emitter.instruction("call __rt_array_push_str");                            // append the current owned CSV field into the result string array
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the possibly grown result array pointer after appending the current field
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the result string array once the final field has been appended
    emitter.label("__rt_fgetcsv_ret_x86");
    emitter.instruction("add rsp, 88");                                         // release the CSV parser spill slots before returning the result array
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the x86_64 CSV parser completes
    emitter.instruction("pop rbx");                                             // restore the raw-field-length register
    emitter.instruction("ret");                                                 // return the parsed CSV row as an indexed array of owned strings

    emitter.label("__rt_fgetcsv_eof_x86");
    emitter.instruction("xor eax, eax");                                        // no array: the stream had nothing left to read
    emitter.instruction("jmp __rt_fgetcsv_ret_x86");                            // share the common epilogue

    emitter.label("__rt_fgetcsv_comma_x86");
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // preserve the current scan cursor across the field-persist and array-push helper calls
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // preserve the borrowed line end pointer across the field-persist and array-push helper calls
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // preserve the current field start pointer across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // preserve the current field length across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // preserve the quoted-field flag across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 72], rbx");                       // preserve the raw field length across the helper calls
    emitter.instruction("mov rax, r9");                                         // move the current field pointer into the x86_64 field-copy input register
    emitter.instruction("mov rdx, rbx");                                        // move the raw field length into the x86_64 field-copy register
    emitter.instruction("mov rcx, r10");                                        // move the logical field length into the x86_64 field-copy register
    emitter.instruction("call __rt_fgetcsv_undouble");                          // duplicate the current CSV field, collapsing "" to ", before storing it in the result array
    emitter.instruction("mov rsi, rax");                                        // move the owned CSV field pointer into the x86_64 array-push string payload register (rdx already holds the logical length)
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the result array pointer before appending the owned CSV field string
    emitter.instruction("call __rt_array_push_str");                            // append the current owned CSV field into the result string array
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the possibly grown result array pointer after appending the current field
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // restore the scan cursor so CSV parsing can continue after the comma separator
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // restore the borrowed line end pointer after the helper calls
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // restore the quoted-field flag after the helper calls
    emitter.instruction("mov r9, rcx");                                         // start the next CSV field at the current scan cursor right after the comma
    emitter.instruction("xor r10d, r10d");                                      // reset the current field length to zero for the next CSV field
    emitter.instruction("xor ebx, ebx");                                        // reset the raw field length for the next CSV field
    emitter.instruction("jmp __rt_fgetcsv_loop_x86");                           // continue parsing the remaining CSV payload after the comma separator

    // -- field copy helper: collapses escaped quotes ("" -> ") inside quoted fields --
    // Input:  rax = raw field ptr, rdx = raw length, rcx = logical length (after un-doubling)
    // Output: rax = owned heap ptr, rdx = logical length
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv_undouble (x86_64) ---");
    emitter.label_global("__rt_fgetcsv_undouble");
    emitter.instruction("cmp rdx, rcx");                                         // raw length equals logical length when no escaped quotes exist
    emitter.instruction("je __rt_fgetcsv_undouble_plain_x86");                  // plain fields take the ordinary persist path
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer for the helper spill slots
    emitter.instruction("mov rbp, rsp");
    emitter.instruction("sub rsp, 32");                                         // reserve spill slots across the heap allocation call
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save raw source pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save raw length
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save logical (output) length
    emitter.instruction("mov rax, rcx");                                        // allocate exactly the logical length
    emitter.instruction("call __rt_heap_alloc");                                // rax = owned payload pointer
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(1))); // owned-string heap kind word
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the owned-string heap kind header
    emitter.instruction("mov r8, rax");                                         // r8 = destination cursor
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // r9 = source cursor
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // rcx = output bytes remaining
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // r11 = raw bytes remaining
    emitter.label("__rt_fgetcsv_undouble_loop_x86");
    emitter.instruction("test rcx, rcx");                                       // stop once the logical output length is reached
    emitter.instruction("jz __rt_fgetcsv_undouble_done_x86");
    emitter.instruction("movzx eax, BYTE PTR [r9]");                           // load the next raw byte
    emitter.instruction("cmp al, 0x22");                                        // is it a double quote?
    emitter.instruction("jne __rt_fgetcsv_undouble_copy1_x86");                 // ordinary byte copies verbatim
    emitter.instruction("cmp r11, 2");                                          // an escaped quote needs two raw bytes
    emitter.instruction("jb __rt_fgetcsv_undouble_copy1_x86");                 // a lone quote at the tail copies verbatim
    emitter.instruction("movzx edx, BYTE PTR [r9 + 1]");                       // peek at the byte after the quote
    emitter.instruction("cmp dl, 0x22");                                        // is it another quote (escaped "" sequence)?
    emitter.instruction("jne __rt_fgetcsv_undouble_copy1_x86");                 // a lone quote copies verbatim
    emitter.instruction("mov BYTE PTR [r8], al");                               // store the single un-doubled quote
    emitter.instruction("add r8, 1");
    emitter.instruction("add r9, 2");                                           // skip both bytes of the escaped pair
    emitter.instruction("sub r11, 2");                                          // consume two raw bytes
    emitter.instruction("sub rcx, 1");                                          // produce one output byte
    emitter.instruction("jmp __rt_fgetcsv_undouble_loop_x86");
    emitter.label("__rt_fgetcsv_undouble_copy1_x86");
    emitter.instruction("mov BYTE PTR [r8], al");                               // store the byte verbatim
    emitter.instruction("add r8, 1");
    emitter.instruction("add r9, 1");                                           // advance one raw byte
    emitter.instruction("sub r11, 1");                                          // consume one raw byte
    emitter.instruction("sub rcx, 1");                                          // produce one output byte
    emitter.instruction("jmp __rt_fgetcsv_undouble_loop_x86");
    emitter.label("__rt_fgetcsv_undouble_done_x86");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // rdx = logical length
    emitter.instruction("sub r8, rdx");                                         // recover the allocation base pointer
    emitter.instruction("mov rax, r8");                                         // rax = owned heap pointer
    emitter.instruction("add rsp, 32");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
    emitter.label("__rt_fgetcsv_undouble_plain_x86");
    emitter.instruction("mov rdx, rcx");                                        // logical length equals raw length here
    emitter.instruction("jmp __rt_str_persist");                                // plain fields use the ordinary persist copy
}
